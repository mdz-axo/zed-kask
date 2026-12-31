mod reliability;
mod watcher_debug;
mod zed;

use agent_ui::AgentPanel;
use anyhow::{Context as _, Result};
use ardia_browser::ArdiaBrowserHost;
use clap::Parser;
use cli::FORCE_CLI_MODE_ENV_VAR_NAME;
use client::{Client, ProxySettings, RefreshLlmTokenListener, UserStore, ZED_URL_SCHEME};
use collections::HashMap;
use db::kvp::{GlobalKeyValueStore, KeyValueStore};
use editor::Editor;
use extension::ExtensionHostProxy;
use fs::{Fs, RealFs};
use futures::{
    FutureExt, StreamExt,
    channel::{mpsc, oneshot},
    future::FusedFuture,
};
use git::GitHostingProviderRegistry;
use git_ui::clone::clone_and_open;
use gpui::{
    App, AppContext, Application, ApplicationHandle, AsyncApp, EntityId, QuitMode, ShutdownStatus,
    Task, TaskExt, UpdateGlobal as _, WindowHandle,
};

use gpui_tokio::Tokio;
use language::LanguageRegistry;
use project_panel::ProjectPanel;
use prompt_store::PromptBuilder;
use reqwest_client::ReqwestClient;

use assets::Assets;
use parking_lot::Mutex;
use project::{Project, ProjectGroupKey, trusted_worktrees};
use release_channel::{AppCommitSha, AppVersion, ReleaseChannel};
use session::{AppSession, Session};
use settings::{BaseKeymap, Settings, SettingsStore, watch_config_file};
use std::{
    cell::{Cell, RefCell},
    env,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process,
    rc::Rc,
    sync::{Arc, LazyLock, OnceLock},
    time::{Duration, Instant},
};
use theme::{ActiveTheme, GlobalTheme, ThemeRegistry};
use theme_settings::load_user_theme;
use util::{
    ResultExt,
    paths::{PathStyle, SanitizedPath},
};
use uuid::Uuid;
use workspace::{
    AppState, MultiWorkspace, PathList, SerializedWorkspaceLocation, SessionWorkspace, Toast,
    WorkspaceSettings, WorkspaceStore, notifications::NotificationId, restore_multiworkspace,
};
use zed::{
    OpenListener, OpenRequest, RawOpenRequest, app_menus, build_window_options,
    derive_paths_with_position, edit_prediction_registry, handle_cli_connection,
    handle_cli_request, handle_keymap_file_changes, initialize_workspace,
    open_paths_with_positions,
};

use crate::zed::{OpenRequestKind, eager_load_active_theme_and_icon_theme};

#[cfg(all(feature = "memory-audit", target_os = "linux"))]
mod memory_audit;

#[cfg(all(feature = "mimalloc", not(feature = "memory-audit")))]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[cfg(feature = "memory-audit")]
#[global_allocator]
static GLOBAL: bench_metrics::CountingAllocator<mimalloc::MiMalloc> =
    bench_metrics::CountingAllocator::new(mimalloc::MiMalloc);

#[cfg(feature = "memory-audit")]
fn allocation_counter_smoke() -> Result<()> {
    use bench_metrics::allocation_stats;
    use std::hint::black_box;

    const BYTES: usize = 64 * 1024;
    let before = allocation_stats().context("editor allocation counter not installed")?;
    let allocation = black_box(vec![0_u8; BYTES]);
    let held = allocation_stats().context("editor allocation counter unavailable")?;
    drop(black_box(allocation));
    let after = allocation_stats().context("editor allocation counter unavailable")?;
    anyhow::ensure!(
        held.allocations > before.allocations
            && held.allocated_bytes.saturating_sub(before.allocated_bytes) >= BYTES as u64
            && held.live_bytes() - before.live_bytes() >= BYTES as i64
            && after.freed_bytes.saturating_sub(held.freed_bytes) >= BYTES as u64
            && held.live_bytes() - after.live_bytes() >= BYTES as i64,
        "editor allocation counter did not observe the expected {BYTES}-byte allocation and free"
    );
    println!(
        "allocation counter smoke: allocated_delta={} freed_delta={} live_held_delta={} live_after_delta={}",
        held.allocated_bytes - before.allocated_bytes,
        after.freed_bytes - held.freed_bytes,
        held.live_bytes() - before.live_bytes(),
        after.live_bytes() - before.live_bytes(),
    );
    Ok(())
}

fn build_application() -> Application {
    let platform = gpui_platform::current_platform(false);
    if std::env::var("ZED_EXPERIMENTAL_A11Y").as_deref() == Ok("1") {
        Application::with_platform(platform)
    } else {
        Application::new_inaccessible(platform)
    }
}

#[cfg(target_os = "linux")]
mod ardia_launch;

pub struct HostedStartup {
    args: Args,
}

/// Prepare custom paths before the engine host opens any browser storage.
pub fn prepare_hosted_startup() -> anyhow::Result<HostedStartup> {
    #[cfg(target_os = "linux")]
    let arguments = ardia_launch::hosted_arguments()?;
    #[cfg(not(target_os = "linux"))]
    let arguments = [std::ffi::OsString::from("zed-kask")];
    let args = Args::try_parse_from(arguments)?;
    if let Some(directory) = args.user_data_dir.as_deref() {
        paths::set_custom_data_dir(directory);
    }
    Ok(HostedStartup { args })
}

thread_local! {
    static HOSTED_APPLICATION: RefCell<Option<(Application, ArdiaBrowserHost, HostedStartup)>> =
        const { RefCell::new(None) };
    static HOSTED_APPLICATION_HANDLE: RefCell<Option<ApplicationHandle>> =
        const { RefCell::new(None) };
}

/// Runs zed-kask inside the Ardia engine process. The caller owns the engine's
/// native application/loop and supplies the browser host; the returned
/// `ApplicationHandle` stays alive in this thread until `stop_hosted`.
pub fn run_hosted(application: Application, browser: ArdiaBrowserHost, startup: HostedStartup) {
    HOSTED_APPLICATION.with(|slot| {
        *slot.borrow_mut() = Some((application, browser, startup));
    });
    run(true);
}

/// Polls shutdown once and drops the engine-hosted application handle only
/// after every quit observer completes. Returns `false` while the app is
/// borrowed or observers are pending, retaining all hosted state so the
/// external run loop can resume and call again.
pub fn stop_hosted() -> bool {
    let status = HOSTED_APPLICATION_HANDLE.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or(ShutdownStatus::Complete, |handle| handle.shutdown_status())
    });
    match status {
        ShutdownStatus::Complete => {
            HOSTED_APPLICATION_HANDLE.with(|slot| slot.borrow_mut().take());
            HOSTED_APPLICATION.with(|slot| slot.borrow_mut().take());
            true
        }
        ShutdownStatus::Borrowed | ShutdownStatus::ObserversPending => false,
    }
}

/// Runs `f` against the engine-hosted application, if one is active.
pub fn with_hosted_app(f: impl FnOnce(&mut App)) -> bool {
    HOSTED_APPLICATION_HANDLE.with(|slot| {
        if let Some(handle) = slot.borrow().as_ref() {
            handle.update(f);
            true
        } else {
            false
        }
    })
}

fn files_not_created_on_launch(errors: HashMap<io::ErrorKind, Vec<&Path>>) {
    let message = "Zed failed to launch";
    let error_details = errors
        .into_iter()
        .flat_map(|(kind, paths)| {
            #[allow(unused_mut)] // for non-unix platforms
            let mut error_kind_details = match paths.len() {
                0 => return None,
                1 => format!(
                    "{kind} when creating directory {:?}",
                    paths.first().expect("match arm checks for a single entry")
                ),
                _many => format!("{kind} when creating directories {paths:?}"),
            };

            #[cfg(unix)]
            {
                if kind == io::ErrorKind::PermissionDenied {
                    error_kind_details.push_str("\n\nConsider using chown and chmod tools for altering the directories permissions if your user has corresponding rights.\
                        \nFor example, `sudo chown $(whoami):staff ~/.config` and `chmod +uwrx ~/.config`");
                }
            }

            Some(error_kind_details)
        })
        .collect::<Vec<_>>().join("\n\n");

    eprintln!("{message}: {error_details}");
    build_application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let open_window = cx.open_window(gpui::WindowOptions::default(), |_, cx| {
                cx.new(|_| gpui::Empty)
            });
            cx.spawn(async move |cx| {
                if let Ok(window) = open_window {
                    window
                        .update(cx, |_, window, cx| {
                            let response = window.prompt(
                                gpui::PromptLevel::Critical,
                                &message,
                                Some(&error_details),
                                &["Exit"],
                                cx,
                            );

                            cx.spawn_in(window, async move |_, cx| {
                                response.await?;
                                cx.update(|_, cx| cx.quit())
                            })
                            .detach_and_log_err(cx);
                        })
                        .log_err();
                } else {
                    fail_to_open_window_async(anyhow::anyhow!("{message}: {error_details}"), cx)
                }
            })
            .detach();
        })
}

fn fail_to_open_window_async(e: anyhow::Error, cx: &mut AsyncApp) {
    cx.update(|cx| fail_to_open_window(e, cx));
}

fn fail_to_open_window(e: anyhow::Error, _cx: &mut App) {
    eprintln!(
        "Zed failed to open a window: {e:?}. See https://zed.dev/docs/linux for troubleshooting steps."
    );
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    {
        process::exit(1);
    }

    // Maybe unify this with gpui::platform::linux::platform::ResultExt::notify_err(..)?
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        use ashpd::desktop::notification::{Notification, NotificationProxy, Priority};
        _cx.spawn(async move |_cx| {
            let Ok(proxy) = NotificationProxy::new().await else {
                process::exit(1);
            };

            let notification_id = "dev.zed.Oops";
            proxy
                .add_notification(
                    notification_id,
                    Notification::new("Zed failed to launch")
                        .body(Some(
                            format!(
                                "{e:?}. See https://zed.dev/docs/linux for troubleshooting steps."
                            )
                            .as_str(),
                        ))
                        .priority(Priority::High)
                        .icon(ashpd::desktop::Icon::with_names(&[
                            "dialog-question-symbolic",
                        ])),
                )
                .await
                .ok();

            process::exit(1);
        })
        .detach();
    }
}
static STARTUP_TIME: OnceLock<Instant> = OnceLock::new();

// zed-kask: D8 — the inference IPC socket path is managed by
// `kask_bridge::inference_socket` (a re-settable `Mutex<String>`) instead of a
// local `OnceLock<String>`. The `OnceLock` could not be updated when the IPC
// server restarted (e.g. when the real model resolved after the no-op
// fallback), leaving MCP servers with a stale socket path. `kask_bridge` owns
// the state; `main.rs` calls `set_inference_socket_path` /
// `get_inference_socket_path`.

/// Per-window call ceiling seeded for the `kask-panel` persona (the kask panels'
/// `ToolInvoker`).
///
/// This is a runaway-loop breaker and a usage meter, not an authority: one call
/// is charged per tool invocation and the cap owns a 10-second refill window, so
/// normal activity never reaches it while a non-terminating delegated loop stays
/// bounded to `ceiling` calls per window.
///
/// Seeding is no longer load-bearing for correctness. `charge_call_metered`
/// auto-registers an unseeded agent at
/// `hkask_regulation::DEFAULT_RUNAWAY_CALL_CEILING` and logs the gap instead of
/// refusing — the prior fail-closed behavior silently broke paths that mint
/// *different* personas than the one seeded here. This seed now only sets an
/// explicit ceiling for the panel persona.
const KASK_PANEL_CALL_CAP: u32 = 10_000;

/// Install a panic hook that logs the panic (location + payload + backtrace)
/// via `log::error!` so it appears in `Zed.log`, then chains to the default
/// hook (stderr). Without this, a main-thread GPUI panic aborts the process
/// and leaves no trace in `Zed.log` — the default hook writes to stderr, which
/// the log file does not capture, so a desktop-launched crash is invisible.
/// `force_capture()` ignores `RUST_BACKTRACE` so the trace is always recorded
/// on the crash path (the cost is fine for a rare, fatal panic).
fn install_panic_hook() {
    install_panic_hook_with_flush(zlog::flush);
}

fn install_panic_hook_with_flush(flush: impl Fn() + Send + Sync + 'static) {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown location>".to_string());
        let payload = info.payload();
        let msg = if let Some(s) = payload.downcast_ref::<&'static str>() {
            (*s).to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_string()
        };
        let backtrace = std::backtrace::Backtrace::force_capture();
        record_panic_and_chain(&location, &msg, &backtrace, &flush, &|| {
            default_hook(info);
        });
    }));
}

fn record_panic_and_chain(
    location: &str,
    message: &str,
    backtrace: &std::backtrace::Backtrace,
    flush: &dyn Fn(),
    chained: &dyn Fn(),
) {
    log::error!("PANIC at {location}: {message}\nbacktrace:\n{backtrace}");
    flush();
    chained();
}

#[cfg(test)]
mod panic_hook_tests {
    use std::sync::{Arc, Mutex};

    use super::record_panic_and_chain;

    #[test]
    fn panic_record_flushes_before_chaining() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let flush_events = Arc::clone(&events);
        let chain_events = Arc::clone(&events);

        record_panic_and_chain(
            "probe.rs:1:1",
            "flush probe",
            &std::backtrace::Backtrace::force_capture(),
            &move || {
                flush_events.lock().expect("flush event lock").push("flush");
            },
            &move || {
                chain_events.lock().expect("chain event lock").push("chain");
            },
        );

        assert_eq!(
            *events.lock().expect("event log lock"),
            vec!["flush", "chain"]
        );
    }
}

pub fn run(hosted: bool) {
    install_panic_hook();
    STARTUP_TIME.get_or_init(|| Instant::now());

    // If this process was re-executed as a Linux sandbox helper, run that mode
    // without returning. Must run before argument parsing: the wrapped command's
    // args are appended verbatim and would otherwise be misinterpreted as Zed's
    // own arguments.
    sandbox::run_sandbox_launcher_if_invoked();
    #[cfg(target_os = "linux")]
    sandbox_linux::run_hidden_entrypoint_if_invoked();

    #[cfg(unix)]
    util::prevent_root_execution();

    let (hosted_app, hosted_browser, args) = if hosted {
        let (app, browser, startup) = HOSTED_APPLICATION
            .with(|slot| slot.borrow_mut().take())
            .expect("run_hosted supplies the engine application and browser");
        (Some(app), Some(browser), startup.args)
    } else {
        (None, None, Args::parse())
    };

    #[cfg(feature = "memory-audit")]
    if args.allocation_counter_smoke {
        if let Err(error) = allocation_counter_smoke() {
            eprintln!("{error:#}");
            process::exit(1);
        }
        return;
    }

    // `zed --askpass` Makes zed operate in nc/netcat mode for use with askpass
    #[cfg(not(target_os = "windows"))]
    if let Some(socket) = &args.askpass {
        askpass::main(socket);
        return;
    }

    // zed-kask: D120 — Sentry/minidump crash handler removed; Windows ETW tracing removed.

    // `zed --printenv` Outputs environment variables as JSON to stdout.
    if args.printenv {
        util::shell_env::print_env();
        return;
    }

    if args.dump_all_actions {
        dump_all_gpui_actions();
        return;
    }

    #[cfg(all(feature = "memory-audit", target_os = "linux"))]
    let audit_workspace = if args.memory_audit_cycle || args.memory_audit_batch {
        match memory_audit::prepare_profile(&args) {
            Ok(workspace) => Some(workspace),
            Err(error) => {
                eprintln!("memory audit startup failed: {error:#}");
                process::exit(1);
            }
        }
    } else {
        None
    };
    #[cfg(not(all(feature = "memory-audit", target_os = "linux")))]
    let audit_workspace: Option<String> = None;

    let restart_arguments = if let Some(directory) = args.user_data_dir.as_deref() {
        let directory = if hosted {
            paths::data_dir()
        } else {
            paths::set_custom_data_dir(directory)
        };
        vec![
            std::ffi::OsString::from("--user-data-dir"),
            directory.as_os_str().to_owned(),
        ]
    } else {
        Vec::new()
    };

    #[cfg(target_os = "windows")]
    match util::get_zed_cli_path() {
        Ok(path) => askpass::set_askpass_program(path),
        Err(err) => {
            eprintln!("Error: {}", err);
            if std::option_env!("ZED_BUNDLE").is_some() {
                process::exit(1);
            }
        }
    }

    let file_errors = init_paths();
    if !file_errors.is_empty() {
        files_not_created_on_launch(file_errors);
        return;
    }

    bootstrap_kask_process_env_single_threaded();

    zlog::init();

    // zed-kask: always write the log file; a PTY stdout is mirrored in
    // addition, never substituted. Upstream logs to stdout only when run
    // from a terminal, which leaves no on-disk record — the 2026-08-29
    // settings-reactivity investigation was blocked because every warn
    // went to a PTY that had scrolled away and no Zed-Kask.log existed.
    // File logging must never silently fail: if the file cannot be opened,
    // fall back to stdout so the failure is at least visible.
    if let Err(err) = zlog::init_output_file(paths::log_file(), Some(paths::old_log_file())) {
        eprintln!("Could not open log file: {err}... Defaulting to stdout");
        zlog::init_output_stdout();
    }
    if stdout_is_a_pty() {
        zlog::init_output_stdout();
    }
    ztracing::init();
    // zed-kask: D8 — catalogue managed DB paths before any consumer opens.
    if let Err(error) = kask_bridge::initialize_database_inventory() {
        log::error!("Database inventory initialization failed: {error}");
        return;
    }

    // zed-kask: D9 — apply a scheduled DB passphrase rotation before any
    // consumer opens a database. A failure keeps every database and the
    // keychain on the old passphrase; the pending intent stays surfaced on
    // the Security page for cancellation or the next startup's retry.
    if let Err(error) = kask_bridge::run_pending_db_passphrase_rotation() {
        log::error!("Pending DB passphrase rotation failed: {error}");
    }

    // zed-kask: `.env` file loading has been removed. API keys must be
    // configured via the settings UI (keychain) or shell environment
    // variables. The keychain is the single source of truth — keys set
    // via the settings UI are mirrored to each provider's `api_url` so
    // the `ApiKeyState` keychain read finds them.

    #[cfg(unix)]
    util::increase_open_file_limit().log_err();

    let version = option_env!("ZED_BUILD_ID");
    let app_commit_sha =
        option_env!("ZED_COMMIT_SHA").map(|commit_sha| AppCommitSha::new(commit_sha.to_string()));
    let app_version = AppVersion::load(env!("CARGO_PKG_VERSION"), version, app_commit_sha.clone());

    if args.system_specs {
        let system_specs = system_specs::SystemSpecs::new_stateless(
            app_version,
            app_commit_sha,
            *release_channel::RELEASE_CHANNEL,
            client::telemetry::guessed_os_name(),
            client::telemetry::os_version(),
        );
        println!("Zed System Specs (from CLI):\n{}", system_specs);
        return;
    }

    rayon::ThreadPoolBuilder::new()
        .num_threads(std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2)))
        .stack_size(10 * 1024 * 1024)
        .thread_name(|ix| format!("RayonWorker{}", ix))
        .build_global()
        .unwrap();

    log::info!(
        "========== starting zed version {}, sha {} ==========",
        app_version,
        app_commit_sha
            .as_ref()
            .map(|sha| sha.short())
            .as_deref()
            .unwrap_or("unknown"),
    );

    #[cfg(windows)]
    check_for_conpty_dll();

    #[cfg(target_os = "linux")]
    if !hosted && audit_workspace.is_none() {
        if let Err(error) =
            ardia_launch::exec(&std::env::args_os().collect::<Vec<_>>(), paths::data_dir())
        {
            eprintln!("Cannot start the Ardia-hosted editor: {error:#}");
            process::exit(1);
        }
        return;
    }

    let app = hosted_app
        .unwrap_or_else(build_application)
        .with_assets(Assets)
        .with_restart_arguments(restart_arguments);

    let app_db = db::AppDatabase::new();
    let system_id = app.background_executor().spawn(system_id());
    let installation_id = app
        .background_executor()
        .spawn(installation_id(KeyValueStore::from_app_db(&app_db)));
    let _background_executor = app.background_executor();

    let (open_listener, mut open_rx) = OpenListener::new();

    let failed_single_instance_check = if audit_workspace.is_some()
        || *zed_env_vars::ZED_STATELESS
        || *release_channel::RELEASE_CHANNEL == ReleaseChannel::Dev
    {
        false
    } else {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            crate::zed::listen_for_cli_connections(open_listener.clone()).is_err()
        }

        #[cfg(target_os = "windows")]
        {
            !crate::zed::windows_only_instance::handle_single_instance(open_listener.clone(), &args)
        }

        #[cfg(target_os = "macos")]
        {
            use zed::mac_only_instance::*;
            ensure_only_instance() != IsOnlyInstance::Yes
        }
    };
    if failed_single_instance_check {
        println!("zed is already running");
        return;
    }

    let session_id = Uuid::new_v4().to_string();
    let session = app.background_executor().spawn(Session::new(
        session_id,
        KeyValueStore::from_app_db(&app_db),
    ));

    // zed-kask: D120 — Sentry/minidump crash handler removed.

    let git_hosting_provider_registry = Arc::new(GitHostingProviderRegistry::new());
    let git_binary_path =
        if cfg!(target_os = "macos") && option_env!("ZED_BUNDLE").as_deref() == Some("true") {
            app.path_for_auxiliary_executable("git")
                .context("could not find git binary path")
                .log_err()
        } else {
            None
        };
    if let Some(git_binary_path) = &git_binary_path {
        log::info!("Using git binary path: {:?}", git_binary_path);
    }

    let fs = RealFs::new(git_binary_path, app.background_executor());
    let (user_keymap_file_rx, user_keymap_watcher) = watch_config_file(
        &app.background_executor(),
        fs.clone(),
        paths::keymap_file().clone(),
    );

    let shell_env_loaded = if !stdout_is_a_pty() {
        app.background_executor().spawn(async {
            #[cfg(unix)]
            util::load_login_shell_environment().await.log_err();
        })
    } else {
        gpui::Task::ready(())
    };

    app.on_open_urls({
        let open_listener = open_listener.clone();
        move |urls| {
            open_listener.open(RawOpenRequest {
                urls,
                diff_paths: Vec::new(),
                ..Default::default()
            })
        }
    });
    app.on_reopen(move |cx| {
        if let Some(app_state) = AppState::try_global(cx) {
            cx.spawn({
                async move |cx| {
                    if let Err(e) = restore_or_create_workspace(app_state, cx).await {
                        fail_to_open_window_async(e, cx)
                    }
                }
            })
            .detach();
        }
    });

    let on_launch = move |cx: &mut App| {
        if let Some(browser) = hosted_browser {
            match util::current_zed_exe() {
                Ok(launcher) => cx.set_restart_path(launcher),
                Err(error) => log::error!("Cannot resolve the Zed restart launcher: {error}"),
            }
            cx.set_global(browser);
        }
        cx.set_global(app_db);
        ardia_browser::init(cx);
        let db_trusted_paths = match workspace::WorkspaceDb::global(cx).fetch_trusted_worktrees() {
            Ok(trusted_paths) => trusted_paths,
            Err(e) => {
                log::error!("Failed to do initial trusted worktrees fetch: {e:#}");
                Default::default()
            }
        };
        trusted_worktrees::init(db_trusted_paths, cx);
        menu::init();
        zed_actions::init();

        release_channel::init(app_version, cx);

        // zed-kask: D3/D8 — F2: kask tokio runtime (replaces upstream's gpui_tokio::init).
        // Build the kask tokio runtime and register it as the GPUI-global tokio
        // runtime via gpui_tokio. This eliminates the split-brain between a
        // separate "kask_tokio_runtime" and gpui_tokio's own runtime — all
        // kask async code (CyberneticsLoop, MetacognitionLoop, MCP server
        // launches, embedding HTTP calls, inference IPC, skill manifest
        // execution) now routes through Tokio::spawn(cx, ...) /
        // Tokio::handle(cx), the same pattern zed's own code uses
        // (extension_host).
        //
        // The runtime is multi-threaded with more workers than gpui_tokio's
        // default 2, because kask drives MCP server I/O, embedding HTTP calls,
        // and regulation loops concurrently.
        let kask_tokio_runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_name("kask-tokio")
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("failed to build kask tokio runtime — cannot start regulation loops");
        let kask_runtime_handle = kask_tokio_runtime.handle().clone();
        // The runtime is owned by GlobalTokio (registered below) for the
        // lifetime of the app. Dropping GlobalTokio on app shutdown will
        // shutdown_background the runtime.
        gpui_tokio::init_from_handle(cx, kask_runtime_handle);
        std::mem::forget(kask_tokio_runtime);

        // D1: The skill tool follows upstream Zed — it reads the SKILL.md body
        // and returns it to the agent. No manifest cascade. The `lisp_eval`
        // and `render_template` tools are available for skill composition.
        //
        // The built-in kask MCP servers come from the canonical registry in
        // `kask_bridge::BUILT_IN_MCP_SERVERS` (single source of truth).

        // D3: Construct the McpRuntime (manages MCP server child processes).
        // The McpRuntime provides inherent tool dispatch with a per-agent
        // call meter (one call charged per invocation, runaway-loop breaker) and
        // reg.tool.* span emission. It does NOT authorize. MCP servers
        // are started as child processes (stdio).
        //
        // Server auto-launch happens after settings::init() (below) so we
        // can read KaskSettings to determine which servers to load.
        //
        // The regulation system (CyberneticsLoop, RegulationLedger, call caps)
        // is wired here so all tool invocations are governed. The CyberneticsLoop
        // runs sense→compare→compute→act cycles on background tasks; the
        // RegulationLedger tracks variety and algedonic alerts; the per-agent
        // `CallCap` bounds governed tool calls per cap-owned refill window.
        //
        // The event sink starts as `NoopEventSink` — the durable
        // `RegulationArchive` (on the curator's curator.db, the same DB the
        // curator MCP server's `reg_query`/`curator_algedonic_log` tools
        // read) requires the DB passphrase, which only resolves after the
        // Zed user logs in. The deferred task upgrades both sinks
        // (cybernetics loop + MCP runtime governance) once provisioning
        // completes. Spans emitted before the upgrade are dropped — the
        // same degradation the previous LedgerSink had (it broadcast to a
        // subscriber bus with zero subscribers).
        // zed-kask: D3/D6/D8 — F3: alert channel + regulation ledger + event sink.
        // The ledger is constructed after `set_points` is loaded (below) so that
        // history caps (`max_skill_span_history`) are
        // wired from YAML config. See `RegulationLedger::with_set_points`.
        // Create the alert channel: CyberneticsLoop sends alerts →
        // MetacognitionLoop receives them. This closes the feedback loop.
        let (alert_tx, alert_rx) = tokio::sync::mpsc::unbounded_channel();

        let event_sink: std::sync::Arc<dyn hkask_types::RegulationSink> =
            std::sync::Arc::new(hkask_regulation::NoopEventSink);

        // zed-kask: install the SettingsStore global and load user/global
        // settings.json files via `watch_settings_files` BEFORE reading
        // `KaskSettings` from the global store (S175-F01). Reading before
        // `watch_settings_files` yielded compiled-in `KaskSettings::default()`
        // and silently ignored `kask.data_dir`, `kask.curator.always_on`,
        // `kask.curator.algedonic_threshold`, `kask.mcp.load_default`, and
        // `kask.mcp.overrides`.
        settings::init(cx);
        let release_channel = ReleaseChannel::global(cx);
        cx.set_app_identity(release_channel.app_id(), release_channel.display_name());
        if let Some(app_commit_sha) = app_commit_sha {
            AppCommitSha::set_global(app_commit_sha, cx);
        }
        // zed-kask: D8 — F8: global Fs registration (replaces upstream's set_global).
        <dyn fs::Fs>::set_global(fs.clone(), cx);
        zlog_settings::init(cx);
        zed::watch_settings_files(fs.clone(), cx);
        handle_keymap_file_changes(user_keymap_file_rx, user_keymap_watcher, cx);

        let kask_settings_for_mcp = kask_bridge::KaskSettings::get_global(cx).clone();

        // zed-kask: D28 — Standardized Artifact Storage.
        // Wire the canonical kask data-root threads DB path into the agent
        // crate's threads database via `KaskSettings::resolved_data_dir()`
        // so `kask.data_dir` in settings.json stays aligned with MCP children.
        let kask_threads_db_path = kask_settings_for_mcp
            .resolved_data_dir()
            .join("threads/threads.db");
        agent::set_threads_db_path_override(Some(kask_threads_db_path));

        // zed-kask: D28 — Standardized Artifact Storage.
        // Wire the canonical kask data-root skills directory and the visible
        // artifacts directory (`~/Documents/zk-data` by default, or the
        // operator's `kask.artifacts_dir` setting) into the agent tool layer.
        // Using `KaskSettings::resolved_data_dir()` / `resolved_artifacts_dir()`
        // keeps in-process file tools aligned with `KaskSettings::mcp_env()`
        // when custom directories are configured in settings.json.
        let kask_skills_dir = kask_settings_for_mcp
            .resolved_data_dir()
            .join(hkask_types::agent_paths::SKILLS_DIR);
        agent_skills::set_global_skills_dir_override(Some(kask_skills_dir));
        agent::set_kask_artifacts_dir_override(Some(
            kask_settings_for_mcp.resolved_artifacts_dir(),
        ));

        // zed-kask: one root rule for the seeded template registry. The
        // shared `KaskSettings::resolved_template_root()` — the same rule
        // `mcp_env()` emits as `HKASK_TEMPLATE_ROOT` (operator `kask.data_dir`
        // setting, else env, else platform default) — owns where the seeded
        // copy lives; main.rs previously re-derived it with the env-only
        // `resolve_under_data_dir` rule, so a custom `kask.data_dir` diverged
        // the writer from the reader. In debug PTY dev runs, `render_template`
        // reads the live source tree anchored at startup CWD so template edits
        // take effect without recompilation; in release and non-PTY launches,
        // both `render_template` and MCP servers use the seeded copy (wired
        // after `template_seed_task` completes so early tool calls never race
        // a fresh seed).
        let template_registry_templates = kask_settings_for_mcp
            .resolved_template_root()
            .join("templates");
        let dev_templates_dir = std::env::current_dir()
            .ok()
            .map(|dir| dir.join("kask/registry/templates"));
        let template_base_path = resolve_template_base_path(
            cfg!(debug_assertions),
            stdout_is_a_pty(),
            dev_templates_dir,
            template_registry_templates.clone(),
        );
        let uses_seeded_templates = template_base_path == template_registry_templates;
        log::info!(
            "Resolved kask template base path: {}",
            template_base_path.display()
        );
        if !uses_seeded_templates {
            agent::set_template_base_path(template_base_path.clone());
        }
        let seeded_template_base_for_deferred = uses_seeded_templates.then_some(template_base_path);

        // Seed templates to the registry path so MCP servers (e.g. corpus)
        // find them regardless of dev/prod. The `render_template`
        // tool uses the live source tree in debug PTY dev runs (via
        // `template_base_path` above); in release builds and non-PTY launches
        // both point at the seeded copy. Only changed, missing, or corrupted
        // files are written (atomically via temp+rename). The deferred kask
        // startup task awaits `template_seed_task` before opening
        // RealMemoryPort or spawning MCP servers so consumers never race a
        // fresh seed.
        let seed_dir = template_registry_templates;
        let seed_fs = fs.clone();
        let template_seed_task = cx.spawn(async move |_cx| {
            agent_skills::seed_templates(seed_fs.as_ref(), &seed_dir).await;
        });

        // zed-kask: Load shipped skills from the checkout in development (or
        // seed them for an installed build) and publish one global catalog
        // so the Settings → AI → Skills page works before the agent panel.
        // The lazy scan in `run_skills_scan` (triggered by agent-panel
        // interaction) will refresh the SkillIndex with project skills when
        // a project context is built; `NativeAgent::new` preserves an existing
        // SkillIndex rather than overwriting it with an empty default. If the
        // agent publishes first, the delayed startup result must not erase its
        // project skills or replace its newer disk-loaded global catalog.
        let skills_dir = agent_skills::global_skills_dir();
        let skills_fs: Arc<dyn Fs> = fs.clone();
        cx.spawn(async move |cx| {
            agent_skills::seed_shipped_skills(skills_fs.as_ref(), &skills_dir).await;
            let loaded =
                agent_skills::load_authoritative_global_skills(&skills_fs, &skills_dir).await;
            let global_skills: Vec<agent_skills::Skill> = loaded
                .into_iter()
                .filter_map(|result| result.ok())
                .collect();
            let verified_core =
                agent_skills::verify_core_skill_contents(skills_fs.as_ref(), &global_skills).await;
            let _ = cx.update(|cx| {
                agent_skills::SkillIndex::publish_verified_globals(
                    global_skills,
                    &verified_core,
                    cx,
                );
            });
        })
        .detach();

        // zed-kask: D8 — F4: algedonic threshold → variety_max_deficit (Guardrail).
        // Wire `kask.curator.algedonic_threshold` (0.0–1.0, default 0.8) to
        // scale `SetPoints.variety_max_deficit` (default 100.0). Higher
        // threshold = more sensitive = lower deficit tolerance. Mapping:
        //   variety_max_deficit = DEFAULT_VARIETY_MAX_DEFICIT * (1.0 - threshold)
        // clamped to [1.0, DEFAULT_VARIETY_MAX_DEFICIT] so threshold=1.0
        // doesn't produce 0.0 (which fails validation). This wires the
        // previously-dead `algedonic_threshold` setting to a real enforcement
        // point (the `.rules` "Advertised invariants need enforcement points"
        // trap).
        let mut set_points = hkask_regulation::load_set_points();
        let algedonic_threshold = kask_settings_for_mcp.curator.algedonic_threshold;
        let scaled = hkask_regulation::DEFAULT_VARIETY_MAX_DEFICIT * (1.0 - algedonic_threshold);
        set_points.variety_max_deficit = scaled.max(1.0);
        // zed-kask: D3/D6/D8 — F3: regulation ledger constructed with set_points
        // so history caps (max_skill_span_history) are
        // configurable via YAML. Previously constructed with `::default()` which
        // used hardcoded caps.
        let regulation_ledger = std::sync::Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::with_set_points(
                hkask_regulation::DEFAULT_VARIETY_MAX_DEFICIT as u64,
                &set_points,
            ),
        ));
        // zed-kask: D3/D8 — CuratorDirective channel wiring.
        // Create the channel: the Curator's `curator_directive` tool sends
        // directives via the sink, and the CyberneticsLoop's `process_inbox`
        // drains them. The sink converts the tool-local `CuratorDirectiveRequest`
        // (agent-name strings) to `hkask_types::CuratorDirective` (WebIDs) before
        // sending.
        let (directive_tx, directive_rx) =
            tokio::sync::mpsc::unbounded_channel::<hkask_types::CuratorDirective>();
        let cybernetics_loop_inner = hkask_regulation::CyberneticsLoop::with_set_points(
            regulation_ledger.clone(),
            set_points,
        )
        .with_alerts_channel(alert_tx)
        .with_curator_directive_channel(directive_rx)
        .with_event_sink(event_sink.clone());
        // zed-kask: D3/D8 — F5: kask-panel gas budget persona (call cap seed).
        // Seed a call cap for the `kask-panel` persona (see
        // `KASK_PANEL_CALL_CAP` for the rationale — fail-closed gate, no other
        // production cap-creation path). The McpRuntime's governance gate would
        // otherwise refuse every governed panel tool call with
        // `EnergyBudgetExceeded`.
        {
            let panel_webid =
                hkask_types::WebID::from_persona(hkask_types::event::KASK_PANEL_PERSONA.as_bytes());
            cx.foreground_executor().block_on(
                cybernetics_loop_inner.register_call_cap(panel_webid, KASK_PANEL_CALL_CAP),
            );
            log::info!("seeded kask-panel call cap (ceiling {KASK_PANEL_CALL_CAP} calls/window)");
        }
        // zed-kask: context-server health source for the cybernetics loop.
        //
        // Without this, the loop reports `signal_count=0` while every MCP
        // context server is hung on `initialize` (the 600s timeout storm).
        // The source is updated by a foreground poller in the reliability
        // module (which already polls workspace/project state on a timer).
        // The source is wired here via the `with_*` builder because the loop
        // is about to be wrapped in `Arc<RwLock<...>>`; a clone is kept for
        // the poller to update.
        let context_server_health_source =
            std::sync::Arc::new(kask_bridge::BridgeContextServerHealthSource::new());
        let context_server_health_source_for_poller = context_server_health_source.clone();
        // zed-kask: OCR health source for the cybernetics loop.
        //
        // Without this, the loop reports `signal_count=0` during an OCR
        // silent-failure storm (a dead-but-responsive OCR endpoint returning
        // HTTP 200 with empty content on every Complex page) — the
        // `reg.pipeline.ocr.silent_failure` warns live in the corpus
        // subprocess's tracing, which the loop's ledger/DB sensors cannot
        // see. The source reads the corpus server's cross-process health
        // file (`mcp/corpus/ocr-health.json`, written by its
        // `OcrHealthRecorder`); the `OcrHealthSensor` emits
        // `SignalMetric::OcrSilentFailures`, and the policy escalates to
        // Curation for operator attention.
        let ocr_health_source = std::sync::Arc::new(kask_bridge::BridgeOcrHealthSource::new());
        let cybernetics_loop_inner = cybernetics_loop_inner
            .with_context_server_health_source(context_server_health_source)
            .with_ocr_health_source(ocr_health_source);
        let cybernetics_loop =
            std::sync::Arc::new(tokio::sync::RwLock::new(cybernetics_loop_inner));
        let cybernetics_loop_for_tick = cybernetics_loop.clone();
        let cybernetics_loop_for_panel = cybernetics_loop.clone();
        let mcp_runtime = std::sync::Arc::new(
            hkask_mcp::McpRuntime::new().with_governance(cybernetics_loop, event_sink),
        );
        // Per-thread metering entries are removed when their session is
        // released; the hook keeps the agent crate free of a direct
        // dependency on the governed runtime.
        {
            let runtime = mcp_runtime.clone();
            agent::set_thread_release_hook(std::sync::Arc::new(move |webid, cx| {
                let runtime = runtime.clone();
                gpui_tokio::Tokio::handle(cx).spawn(async move {
                    runtime.release_agent_cap(webid).await;
                });
            }));
        }
        // The runtime's on-demand reconnect (`call_tool_inner → try_reconnect`)
        // spawns a child process, which requires a tokio reactor. Callers on
        // the tokio runtime carry one; a caller on a GPUI executor does not
        // and used to panic with "there is no reactor running", crashing the
        // editor (observed live 2026-08-31 on a scenarios transport loss).
        // Wiring the GPUI-global tokio handle lets the reconnect hop onto it
        // from any executor.
        hkask_mcp::set_spawn_runtime(gpui_tokio::Tokio::handle(&*cx));
        wire_kask_mcp_shutdown(mcp_runtime.clone(), cx);
        log::info!(
            "hKask regulation system wired — tool invocations are governed, regulation spans forwarded to ledger subscribers"
        );

        // zed-kask: agent-path MCP tool outcome recording. The
        // `with_governance` wiring above covers the McpRuntime dispatch path
        // (skills/panel/IPC); the agent path (zed's context-server client)
        // had no regulation wiring, so agent-initiated MCP tool calls were
        // invisible to the ToolReliabilitySensor and the curator. The hook
        // is process-global in the agent crate
        // (`agent::record_mcp_tool_outcome`, called from
        // `ContextServerTool::run`); this closure forwards each outcome to
        // the shared RegulationLedger. The spawn goes through the
        // GPUI-global tokio runtime because `record_outcome` is a
        // tokio-RwLock future — GPUI's background_spawn would panic ("no
        // reactor running"), per the .rules GPUI traps. The domain is the
        // MCP server name, matching `McpRuntime::invoke` so both paths
        // aggregate into the same reliability domain.
        {
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            let ledger_for_agent_outcomes = regulation_ledger.clone();
            agent::set_mcp_tool_outcome_recorder(std::sync::Arc::new(
                move |server_name, tool_name, success, error_kind| {
                    tracing::trace!(
                        target: "reg.tool.agent",
                        server = %server_name,
                        tool = %tool_name,
                        success,
                        "agent-path MCP tool outcome"
                    );
                    let server_name = server_name.to_string();
                    let tool_name = tool_name.to_string();
                    let error_kind = error_kind.map(str::to_string);
                    // Clone per call — the closure is `Fn` (invoked for every
                    // tool call), so it cannot move the captured ledger into
                    // the spawned future.
                    let ledger = ledger_for_agent_outcomes.clone();
                    tokio_handle.spawn(async move {
                        let ledger = ledger.read().await;
                        ledger
                            .record_outcome(&server_name, success, error_kind.as_deref())
                            .await;
                        // Variety feed — the dispatch twin: the tool name is
                        // the observed state, sharing the outcome path's
                        // server-name domain registry so the VarietySensor
                        // sees agent-initiated calls too.
                        ledger.increment_variety(&server_name, &tool_name).await;
                    });
                },
            ));
        }

        // zed-kask: native-first-rate sensor wiring — the drift feedback
        // loop's unsensed leg. Tool failures reach the ledger via the
        // recorder above (and `McpRuntime::with_governance`); instrument
        // ABSENCE had no sensor: a session completing every substantive
        // turn from native generation alone read as healthy because no
        // tool ever failed. The hook fires at turn completion
        // (`Thread::run_turn`, via `agent::record_agent_turn_native_first`);
        // this closure forwards each summary to the shared RegulationLedger
        // on the GPUI-global tokio runtime (`record_agent_turn` is a
        // tokio-RwLock future — GPUI's background_spawn would panic, per
        // the .rules GPUI traps).
        {
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            let ledger_for_turn_summaries = regulation_ledger.clone();
            agent::set_native_first_turn_recorder(std::sync::Arc::new(
                move |substantive, native_first| {
                    tracing::trace!(
                        target: "reg.agent",
                        substantive,
                        native_first,
                        "agent turn instrument summary recorded"
                    );
                    let ledger = ledger_for_turn_summaries.clone();
                    tokio_handle.spawn(async move {
                        let ledger = ledger.read().await;
                        ledger.record_agent_turn(substantive, native_first).await;
                    });
                },
            ));
        }

        // zed-kask: turn-end execution-cost telemetry wiring (tokens, wall-clock
        // duration, rework counters) -> RegulationLedger + TurnExecutionCost span.
        // Resolves the live sink from `mcp_runtime.event_sink()` on every turn so
        // `upgrade_regulation_archive` upgrades persistence atomically (CR-01).
        {
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            let ledger_for_turn_costs = regulation_ledger.clone();
            let runtime_for_turn_costs = mcp_runtime.clone();
            agent::set_turn_cost_recorder(std::sync::Arc::new(move |obs| {
                let end_state = match obs.end_state {
                    agent::turn_hooks::TurnEndState::Completed => {
                        hkask_regulation::TurnEndOutcome::Completed
                    }
                    agent::turn_hooks::TurnEndState::Cancelled => {
                        hkask_regulation::TurnEndOutcome::Cancelled
                    }
                    agent::turn_hooks::TurnEndState::Failed => {
                        hkask_regulation::TurnEndOutcome::Failed
                    }
                };
                let record = hkask_regulation::TurnCostRecord {
                    agent_id: obs.agent_id,
                    model_id: obs.model_id,
                    is_local_model: obs.is_local_model,
                    input_tokens: obs.input_tokens,
                    output_tokens: obs.output_tokens,
                    cache_read_tokens: obs.cache_read_tokens,
                    cache_creation_tokens: obs.cache_creation_tokens,
                    usage_reported: obs.usage_reported,
                    duration_ms: obs.duration_ms,
                    tool_calls_total: obs.tool_calls_total,
                    tool_calls_failed: obs.tool_calls_failed,
                    retry_warnings: obs.retry_warnings,
                    retry_refusals: obs.retry_refusals,
                    end_state,
                };
                tracing::trace!(
                    target: "reg.agent",
                    agent_id = %record.agent_id,
                    duration_ms = record.duration_ms,
                    total_tokens = record.total_tokens(),
                    usage_reported = record.usage_reported,
                    rework_events = record.rework_events(),
                    "agent turn execution cost recorded"
                );
                let ledger = ledger_for_turn_costs.clone();
                let runtime = runtime_for_turn_costs.clone();
                tokio_handle.spawn(async move {
                    if let Some(sink) = runtime.event_sink() {
                        let span_record = hkask_types::event::RegulationRecord::new(
                            hkask_types::WebID::for_agent_name(&record.agent_id),
                            hkask_types::event::Span::from_kind(
                                hkask_types::event::SpanKind::TurnExecutionCost,
                            ),
                            hkask_types::event::CyclePhase::Act,
                            serde_json::to_value(&record).unwrap_or(serde_json::Value::Null),
                            0,
                        );
                        if let Err(e) = sink.persist(&span_record) {
                            tracing::warn!(
                                target: "reg.agent",
                                error = %e,
                                "Failed to persist reg.agent.turn_cost span"
                            );
                        }
                    }
                    let ledger = ledger.read().await;
                    ledger.record_turn_cost(record).await;
                });
            }));
        }

        // zed-kask: neuro-symbolic oracle receipt wiring (closes S1->S4
        // loop for onto_anchor / lisp_eval / lean_check).
        {
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            let ledger_for_ns = regulation_ledger.clone();
            agent::set_neurosymbolic_receipt_recorder(std::sync::Arc::new(
                move |region, oracle, passed, translation_gap, shortcut_risk, note| {
                    let parsed_region = match region {
                        "SD" => hkask_regulation::RoutingRegion::Sd,
                        "SP" => hkask_regulation::RoutingRegion::Sp,
                        "Sem-D" => hkask_regulation::RoutingRegion::SemD,
                        _ => hkask_regulation::RoutingRegion::SemP,
                    };
                    let parsed_oracle = match oracle {
                        "onto_anchor" => hkask_regulation::NeurosymbolicOracle::OntoAnchor,
                        "lisp_eval" => hkask_regulation::NeurosymbolicOracle::LispEval,
                        "lean_check" => hkask_regulation::NeurosymbolicOracle::LeanCheck,
                        "cargo" => hkask_regulation::NeurosymbolicOracle::Cargo,
                        "render_template" => hkask_regulation::NeurosymbolicOracle::RenderTemplate,
                        other => hkask_regulation::NeurosymbolicOracle::Other(other.to_string()),
                    };
                    let receipt = hkask_regulation::NeurosymbolicReceipt {
                        region: parsed_region,
                        oracle: parsed_oracle,
                        passed,
                        translation_gap,
                        shortcut_risk,
                        note: note.map(str::to_string),
                    };
                    let ledger = ledger_for_ns.clone();
                    tokio_handle.spawn(async move {
                        let ledger = ledger.read().await;
                        ledger.record_neurosymbolic_receipt(receipt).await;
                    });
                },
            ));
        }

        // zed-kask: D94 — spec B's observing gate (v1): the claim-gate
        // recorder receives deterministic findings from completed
        // substantive native-first turns (the drift population the
        // native-first sensor counts). The v1 sink is the running log
        // (target `reg.gate`) — the surface where the operator reads
        // regulation output; the durable reg_query surface and the
        // corrective re-prompt land with v2, armed once these observations
        // calibrate the checker's precision (sense before act).
        agent::set_claim_gate_recorder(std::sync::Arc::new(
            |findings: &[agent::ClaimGateFinding]| {
                let classes: Vec<&'static str> =
                    findings.iter().map(|finding| finding.label()).collect();
                let excerpts: Vec<&str> =
                    findings.iter().map(|finding| finding.excerpt()).collect();
                tracing::warn!(
                    target: "reg.gate",
                    classes = ?classes,
                    excerpts = ?excerpts,
                    "claim-gate: a substantive native-first turn delivered instrument-shaped claims (percentages without lisp_eval, citations without the research ledger)"
                );
            },
        ));

        // zed-kask: D59 — skill outcome recording, the observe stage of the
        // skill learning loop (DIAG-ARCH-LEARNING-LOOP-001). One recorder for
        // the whole process: every outcome feeds the RegulationLedger
        // (`sense_feedback_drift`), and once the curator archive opens in the
        // deferred task (`skill_outcome_archive` below) each outcome is also
        // persisted as a durable `reg.skill.<id>.outcome` record that the
        // gemba walk's gemba walk reads via `reg_query`.
        let skill_outcome_archive: std::sync::Arc<
            std::sync::OnceLock<kask_bridge::CuratorRegulationArchive>,
        > = std::sync::Arc::default();
        {
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            let ledger_for_skill_outcomes = regulation_ledger.clone();
            let archive_for_outcomes = skill_outcome_archive.clone();
            agent::set_skill_outcome_recorder(std::sync::Arc::new(
                move |skill_id, invoker, success, error| {
                    let mut payload = serde_json::json!({ "success": success, "invoker": invoker });
                    if let Some(error) = error {
                        payload["error"] = serde_json::json!(error);
                    }
                    if let Some(archive) = archive_for_outcomes.get()
                        && let Err(error) = kask_bridge::persist_skill_outcome(
                            archive.as_ref(),
                            skill_id,
                            payload.clone(),
                        )
                    {
                        tracing::warn!(
                            target: "reg.storage",
                            skill_id,
                            %error,
                            "Failed to persist skill outcome; the gemba walk will not see it"
                        );
                    }
                    let skill_id = skill_id.to_string();
                    let ledger = ledger_for_skill_outcomes.clone();
                    tokio_handle.spawn(async move {
                        ledger
                            .read()
                            .await
                            .record_skill_span(
                                &skill_id,
                                hkask_regulation::SkillPhase::Outcome,
                                payload,
                            )
                            .await;
                    });
                },
            ));
        }

        // zed-kask: single spawn authority (I1, 2026-08-29). The governed
        // McpRuntime is the agent's kask tool source: kask servers are no
        // longer registered with the per-project ContextServerStore (that
        // path spawned per-project instances with settings-entry env — the
        // keyless-server defect). Tools surface via this source and dispatch
        // through the runtime, metered by `with_governance` above.
        {
            let source = std::sync::Arc::new(ZedKaskToolSource {
                runtime: mcp_runtime.clone(),
                cache: std::sync::Arc::new(std::sync::RwLock::new(Vec::new())),
            });
            // Event-driven refresh: the runtime signals tool membership and
            // connection changes (discovery, unexpected
            // disconnect, stop, shutdown). The settings view uses the same
            // signal to redraw its liveness-backed status; the cache
            // rebuilds on the signal instead of on a timer — and each rebuild
            // notifies the agent's registries through the process-global
            // surface-change signal. The first iteration runs before the
            // first await, so wiring itself performs the initial cache build
            // and announcement (the deferred launch may have registered
            // servers before this task started).
            let cache = source.cache.clone();
            let runtime = source.runtime.clone();
            let tokio_handle = gpui_tokio::Tokio::handle(&*cx);
            // Install before the Tokio task can publish its first update: a
            // registry cannot replay a notification received while unwired.
            agent::set_kask_tool_source(source);
            tokio_handle.spawn(async move {
                let mut surface_changes = runtime.tool_surface_changes();
                loop {
                    let descriptors = runtime
                        .registered_servers()
                        .await
                        .into_iter()
                        .flat_map(|(server_id, tools)| {
                            tools
                                .into_iter()
                                .map(move |tool| agent::KaskToolDescriptor {
                                    server_id: server_id.clone(),
                                    name: tool.name,
                                    description: tool.description,
                                    input_schema: tool.input_schema,
                                })
                        })
                        .collect();
                    *cache
                        .write()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()) = descriptors;
                    agent::notify_kask_tool_surface_changed();
                    if surface_changes.changed().await.is_err() {
                        // The runtime was dropped — the editor is shutting down.
                        break;
                    }
                }
            });
        }

        // zed-kask: D3/D8 — F6: CyberneticsLoop + MetacognitionLoop tick cycles.
        // Run the CyberneticsLoop's tick cycle and the MetacognitionLoop on
        // the GPUI-global tokio runtime (registered above via
        // gpui_tokio::init_from_handle). All kask async code that uses tokio
        // APIs (timers, I/O, locks, process spawns) must route through
        // Tokio::spawn(cx, ...) — GPUI's background_spawn uses its own
        // thread-pool executor, not a tokio reactor, so spawning tokio code
        // there panics with "there is no reactor running".
        //
        // CyberneticsLoop tick cycle (10s interval).
        // Without this, the RegulationLedger stays empty — no variety
        // counters, no regulation health, no algedonic alerts. The
        // metacognition loop would be sensing a dead system.
        //
        // The spawn is gated on `kask.curator.always_on` (read after
        // `settings::init` below) so an operator who disables the curator
        // gets no background tick cycle. The loop is still constructed above
        // because the McpRuntime governance gate (line ~727) needs it
        // regardless — governed tool calls are charged against the call cap
        // even when the tick cycle isn't running.
        // (`cybernetics_loop_for_tick` was already cloned above, before the
        // `with_governance` move, so it remains usable here.)

        // Curator metacognition loop — runs sense→compare→compute→act cycles.
        // Reads from RegulationLedger (populated by the CyberneticsLoop tick
        // above) and receives alerts from the CyberneticsLoop via the alert
        // channel.
        //
        // This is a self-contained implementation in hkask-regulation.
        // It reads directly from RegulationLedger.
        //
        // A clone of the ledger is hoisted for the kask panel's regulation
        // status bar (wired later in the deferred task's model-dependent
        // wiring block).
        let panel_regulation_ledger = regulation_ledger.clone();
        let regulation_ledger_for_deferred = regulation_ledger.clone();
        let operator_feedback_runtime = gpui_tokio::Tokio::handle(&*cx);
        // The alert sink forwards critical alerts to a GPUI foreground task
        // that dispatches them as toasts, so the user is notified even when
        // the Kask panel is closed. The channel bridges the background tokio
        // task (metacognition loop) to the single-threaded GPUI foreground —
        // `AsyncApp` is not `Send`, so the sink holds only the `Sender`.
        let (alert_sink_tx, alert_sink_rx) =
            tokio::sync::mpsc::unbounded_channel::<hkask_regulation::AlertEvent>();
        spawn_alert_toast_drainer(alert_sink_rx, cx);
        let alert_sink = std::sync::Arc::new(ToastAlertSink::new(alert_sink_tx));
        let (shared_set_points, inference_forecast, sensor_coverage) = {
            let loop_guard = cybernetics_loop_for_tick
                .try_read()
                .expect("cybernetics loop uncontended at startup");
            (
                loop_guard.set_points().clone(),
                loop_guard.inference_forecast_handle(),
                loop_guard.sensor_coverage_handle(),
            )
        };
        let metacognition_loop = std::sync::Arc::new(
            hkask_regulation::MetacognitionLoop::new(regulation_ledger.clone())
                .with_set_points(&shared_set_points)
                .with_inference_forecast_source(inference_forecast)
                .with_sensor_coverage_source(sensor_coverage)
                .with_alert_receiver(alert_rx)
                .with_alert_sink(alert_sink)
                .with_stage_actions({
                    let mut actions = hkask_regulation::StageActions::new();
                    // The gemba walk is a Prompted stage: the
                    // operator's decision is recorded on a board card, and
                    // verified work reaches Done through kanban_task_verify.
                    actions.register(
                        hkask_regulation::TriggerOrigin::Prompted,
                        "gemba_walk_act",
                        vec![
                            "kanban_task_comment".to_string(),
                            "kanban_task_move".to_string(),
                            "kanban_task_verify".to_string(),
                        ],
                    );
                    // Therapy's operator-approved modification path.
                    actions.register(
                        hkask_regulation::TriggerOrigin::Prompted,
                        "therapy_act",
                        vec![
                            "memory_insert".to_string(),
                            "memory_update".to_string(),
                            "memory_resolve_contradiction".to_string(),
                            "curator_memory_prune".to_string(),
                            "curator_memory_dedup".to_string(),
                        ],
                    );
                    // Goal closure and correction are native human
                    // ActionChoice tools, never worker MCP routes.
                    actions.register(
                        hkask_regulation::TriggerOrigin::Prompted,
                        "goal_closure",
                        vec![
                            "kanban_goal_close".to_string(),
                            "kanban_goal_correct_outcome".to_string(),
                        ],
                    );
                    // Skill-maintenance proposals are decided on their
                    // review card; the verdict is recorded there.
                    actions.register(
                        hkask_regulation::TriggerOrigin::Prompted,
                        "skill_maintenance_verdict",
                        vec![
                            "kanban_task_comment".to_string(),
                            "kanban_task_verify".to_string(),
                        ],
                    );
                    // The operator's direct age-prune valve.
                    actions.register(
                        hkask_regulation::TriggerOrigin::Manual,
                        "memory_prune",
                        vec!["curator_memory_prune".to_string()],
                    );
                    actions
                }),
        );
        let metacognition_loop_for_tick = metacognition_loop.clone();

        // Hoisted for the deferred task: once the RealMemoryPort exists,
        // the provider is re-set with the memory-health probe attached so
        // the curator can see its own memory outage.
        let metacognition_loop_for_deferred = metacognition_loop.clone();

        // zed-kask: D8 — F10: the operator's `kask.curator.always_on` decision is
        // a mode fact, not a loop failure. The provider and directive sink
        // carry it so status can say "disabled" and a directive cannot be
        // accepted into a loop that will never drain it.
        let curator_always_on = kask_settings_for_mcp.curator.always_on;

        // zed-kask: D8 — F7: metacognition provider hook (set_metacognition_provider).
        // Wire the metacognition provider so the CuratorStatusTool can read
        // health snapshots from the agent's tool surface.
        let provider = std::sync::Arc::new(
            kask_bridge::BridgeMetacognitionProvider::new(metacognition_loop)
                .with_regulation_enabled(curator_always_on),
        );
        agent::set_metacognition_provider(Some(provider));
        log::info!("Curator metacognition provider wired to CuratorStatusTool");

        // zed-kask: D3/D8 — CuratorDirective sink wiring.
        // Wire the directive sink so the CuratorDirectiveTool can send
        // directives to the CyberneticsLoop. The sink converts the tool-local
        // `CuratorDirectiveRequest` (agent-name strings) to
        // `hkask_types::CuratorDirective` (WebIDs) before sending via the
        // tokio channel.
        let directive_sink: std::sync::Arc<dyn agent::CuratorDirectiveSink> = std::sync::Arc::new(
            kask_bridge::BridgeCuratorDirectiveSink::new(directive_tx, curator_always_on),
        );
        agent::set_curator_directive_sink(Some(directive_sink));
        log::info!("Curator directive sink wired to CuratorDirectiveTool");

        // zed-kask: algedonic log sink wiring.
        // Wire the algedonic log sink so the CuratorClearAlgedonicLogTool
        // can clear reviewed alerts from the in-memory AlgedonicManager log
        // and query the log cap status. The sink wraps the RegulationLedger.
        let algedonic_log_sink: std::sync::Arc<dyn agent::AlgedonicLogSink> =
            std::sync::Arc::new(kask_bridge::BridgeAlgedonicLogSink::new(regulation_ledger));
        agent::set_algedonic_log_sink(Some(algedonic_log_sink));
        log::info!("Algedonic log sink wired to CuratorClearAlgedonicLogTool");
        let mcp_runtime_for_startup = mcp_runtime.clone();
        // No capability token is threaded through the bridge. `McpRuntime::invoke`
        // performs no per-call authorization: its former capability-match gate
        // compared a caller-supplied tool name against itself and could deny
        // nothing. `invoke` takes an `agent: WebID` for call metering
        // only. Delegated-dispatch authority is the per-request `tool_allowlist`
        // in `kask_bridge::inference_ipc_server` (fail-closed) and the
        // per-server MCP env allowlists.

        // D5: Keystore uses `oo7` for all keychain reads/writes in the
        // unified `kask://credentials/*` namespace (same as zed's
        // CredentialsProvider). One keychain, one namespace.
        //
        // zed-kask: D5 — purge the orphaned ABW keychain entry once at
        // startup so no dormant third-party secret survives without a
        // management surface.
        kask_bridge::purge_removed_abw_api_key(cx);
        //
        // zed-kask: D5/D9 (Reduct.cloud removal, 2026-10-22) — same posture:
        // the media server's Reduct cloud connection is gone; purge its
        // orphaned keychain entry once at startup.
        kask_bridge::purge_removed_reduct_api_key(cx);
        //
        // zed-kask: D5 (Firecrawl removal, 2026-12-14) — same posture:
        // the research server's Firecrawl provider is gone; purge its
        // orphaned keychain entry once at startup.
        kask_bridge::purge_removed_firecrawl_api_key(cx);
        //
        // D3: McpRuntime is constructed above so it's available for both the
        // skill execution and the post-settings auto-launch. The
        // model-dependent wiring (skill execution, guard, panel) is
        // deferred to after language_model::init(). The memory port is wired
        // in the deferred task (thread.rs no-ops
        // when the hook is unset).

        // zed-kask: D3/D9 — F9: kask_settings_for_mcp + MCP server launch list.
        // Determine which kask MCP servers to auto-launch based on KaskSettings.
        // The actual launch is in the deferred task (see the
        // deferred task below) so MCP servers can route inference through zed's
        // LanguageModelRegistry via the IPC socket.
        // (`kask_settings_for_mcp` was defined above, before the algedonic-threshold
        // wiring, so it's in scope here.)

        // zed-kask: D8 — F10: curator.always_on gating of tick cycles (Guardrail).
        // Gate the regulation tick cycles on `kask.curator.always_on`.
        // The loops were constructed above (the McpRuntime governance gate
        // needs them regardless), but the tick cycles that drive sense→
        // compare→act only run when the curator is enabled. Default `true`.
        // This wires the previously-dead `always_on` setting to a real
        // enforcement point (the `.rules` "Advertised invariants need
        // enforcement points" trap).
        if curator_always_on {
            gpui_tokio::Tokio::spawn(cx, async move {
                let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
                interval.tick().await; // skip the first immediate tick
                loop {
                    interval.tick().await;
                    let loop_guard = cybernetics_loop_for_tick.read().await;
                    loop_guard.tick().await;
                }
            })
            .detach();
            log::info!("CyberneticsLoop tick cycle started (10s interval)");

            gpui_tokio::Tokio::spawn(cx, async move {
                metacognition_loop_for_tick.run().await;
            })
            .detach();
            log::info!("Curator metacognition loop started (30s tick interval)");
        } else {
            log::info!(
                "Curator always_on=false — regulation tick cycles not started \
                 (McpRuntime governance gate remains active)"
            );
        }

        let servers_to_start: Vec<String> = kask_bridge::BUILT_IN_MCP_SERVERS
            .iter()
            .filter(|server| kask_settings_for_mcp.mcp.server_loaded(server.id))
            .map(|server| server.id.to_string())
            .collect();

        let user_agent = format!(
            "Zed/{} ({}; {})",
            AppVersion::global(cx),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let proxy_url = ProxySettings::get_global(cx).proxy_url();
        let http = {
            let _guard = Tokio::handle(cx).enter();

            ReqwestClient::proxy_and_user_agent(proxy_url, &user_agent)
                .expect("could not start HTTP client")
        };
        cx.set_http_client(Arc::new(http));

        <dyn Fs>::set_global(fs.clone(), cx);

        GitHostingProviderRegistry::set_global(git_hosting_provider_registry, cx);
        git_hosting_providers::init(cx);

        OpenListener::set_global(cx, open_listener.clone());

        extension::init(cx);
        let extension_host_proxy = ExtensionHostProxy::global(cx);

        let client = Client::production(cx);
        cx.set_http_client(client.http_client());
        let mut languages = LanguageRegistry::new(cx.background_executor().clone());
        languages.set_language_server_download_dir(paths::languages_dir().clone());
        let languages = Arc::new(languages);
        cx.set_global(managed_resources::ShellEnvironmentLoaded(
            shell_env_loaded.shared(),
        ));
        ui::observe_scrollbar_settings::<SettingsStore>(cx);

        let managed_resources = AppState::create_managed_resources(fs.clone(), cx);

        debug_adapter_extension::init(extension_host_proxy.clone(), cx);
        languages::init(languages.clone(), fs.clone(), managed_resources.clone(), cx);
        let user_store = cx.new(|cx| UserStore::new(client.clone(), cx));
        let workspace_store = cx.new(|cx| WorkspaceStore::new(client.clone(), cx));

        language_extension::init(
            language_extension::LspAccess::ViaWorkspaces({
                let workspace_store = workspace_store.clone();
                Arc::new(move |cx: &mut App| {
                    workspace_store.update(cx, |workspace_store, cx| {
                        Ok(workspace_store
                            .workspaces()
                            .filter_map(|weak| weak.upgrade())
                            .map(|workspace: gpui::Entity<workspace::Workspace>| {
                                workspace.read(cx).project().read(cx).lsp_store()
                            })
                            .collect())
                    })
                })
            }),
            extension_host_proxy.clone(),
            languages.clone(),
        );

        Client::set_global(client.clone(), cx);

        zed::init(cx);
        #[cfg(target_os = "macos")]
        zed::move_to_applications::init(cx);
        project::Project::init(&client, cx);

        // zed-kask: D3 — the kask namespace guard. Kask built-in servers are
        // NOT registered with zed's per-project ContextServerStore (single
        // spawn authority, 2026-08-29): the governed McpRuntime owns every
        // kask server process and the agent's tool surface routes through
        // `agent::set_kask_tool_source`. This call defensively unregisters
        // any descriptor squatting a kask built-in ID — the extension proxy
        // (context_server_store/extension.rs) registers descriptors under
        // extension-supplied, unnamespaced IDs in this same process-global
        // registry, so an extension can occupy a kask ID and open a second
        // spawn path for it — and removes raw `context_servers` settings
        // entries for kask IDs — a raw entry would spawn a keyless instance
        // through the generic store path. Reactive: a SettingsStore
        // observer re-runs it on every settings change.
        sync_kask_mcp_servers(cx);
        cx.observe_global::<SettingsStore>(sync_kask_mcp_servers)
            .detach();

        // The governed McpRuntime instances (kask panel + skill execution)
        // are started once at login and keep their startup env. A settings
        // change that alters a server's env (e.g. the models settings →
        // their `HKASK_*_MODEL` env vars) restarts it; a `kask.mcp` load/unload toggle
        // stops/starts it through the runtime's own primitives (D45). The
        // restart baseline is recorded by the deferred launch task once
        // servers actually start — an empty baseline means "not launched
        // yet", and the observer's start path is additionally gated on the
        // launch-pass-complete latch below so it never races the deferred
        // launch with an env computed before the inference socket exists.
        let kask_mcp_restart_env: std::sync::Arc<
            std::sync::Mutex<std::collections::HashMap<String, hkask_types::ServerEnv>>,
        > = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        // zed-kask: D45 — set at the end of the deferred launch loop. Before
        // it, "no baseline" means the launch pass has not decided yet and
        // the observer must not start anything; after it, a loaded server
        // with no baseline is a genuine load transition (or a failed start
        // being retried).
        let kask_mcp_launch_pass_complete: std::sync::Arc<std::sync::atomic::AtomicBool> =
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mcp_runtime_for_restart = mcp_runtime.clone();
        let restart_env_for_observer = kask_mcp_restart_env.clone();
        let launch_pass_for_observer = kask_mcp_launch_pass_complete.clone();
        cx.observe_global::<SettingsStore>(move |cx| {
            sync_kask_mcp_runtime_servers(
                mcp_runtime_for_restart.clone(),
                restart_env_for_observer.clone(),
                launch_pass_for_observer.clone(),
                cx,
            );
        })
        .detach();

        debugger_ui::init(cx);
        debugger_tools::init(cx);
        client::init(&client, cx);
        feature_flags::FeatureFlagStore::init(cx);

        let system_id = cx.foreground_executor().block_on(system_id).ok();
        let installation_id = cx.foreground_executor().block_on(installation_id).ok();
        let session = cx.foreground_executor().block_on(session);

        let telemetry = client.telemetry();
        telemetry.start(
            system_id.as_ref().map(|id| id.to_string()),
            installation_id.as_ref().map(|id| id.to_string()),
            session.id().to_owned(),
            cx,
        );
        // zed-kask: D120 — PrivateUserInfoUpdated crash-handler subscription removed.

        let is_new_install = matches!(&installation_id, Some(IdType::New(_)));

        // We should rename these in the future to `first app open`, `first app open for release channel`, and `app open`
        if let (Some(system_id), Some(installation_id)) = (&system_id, &installation_id) {
            match (&system_id, &installation_id) {
                (IdType::New(_), IdType::New(_)) => {
                    telemetry::event!("App First Opened");
                    telemetry::event!("App First Opened For Release Channel");
                }
                (IdType::Existing(_), IdType::New(_)) => {
                    telemetry::event!("App First Opened For Release Channel");
                }
                (_, IdType::Existing(_)) => {
                    telemetry::event!("App Opened");
                }
            }
        }
        let app_session = cx.new(|cx| AppSession::new(session, cx));

        let app_state = Arc::new(AppState {
            managed_resources,
            languages,
            client: client.clone(),
            user_store,
            fs: fs.clone(),
            build_window_options,
            workspace_store,
            session: app_session,
        });
        AppState::set_global(app_state.clone(), cx);

        // D6/D11/MCP-launch (deferred task): Provision the kask agent,
        // wire the memory port, context injector, and launch MCP servers.
        //
        // zed-kask: This task no longer blocks on the Zed user. The kask
        // system has its own identity (curator WebID), its own DB passphrase
        // (from the keychain), and its own DB paths. If the Zed user hasn't
        // resolved, a fallback identity ("kask") is used. See the comment
        // at the top of the spawn block for the full rationale.
        {
            let user_store = app_state.user_store.clone();
            let mcp_runtime_for_deferred = mcp_runtime_for_startup.clone();
            let servers_to_start_clone = servers_to_start;
            let kask_mcp_restart_env_for_deferred = kask_mcp_restart_env;
            let kask_mcp_launch_pass_for_deferred = kask_mcp_launch_pass_complete;
            // Captures for the model-dependent wiring block (moved here from
            // the synchronous startup so it runs in the deferred task and
            // the LanguageModelRegistry is populated). See the
            // "Process-global hooks set at runtime need a startup-failure
            // signal" trap in .rules — these OnceLock-based hooks must be
            // wired from the deferred task, not from startup.
            let mcp_runtime_for_panel = mcp_runtime;
            let cybernetics_loop_for_panel_deferred = cybernetics_loop_for_panel;
            let _panel_regulation_ledger_deferred = panel_regulation_ledger;
            let app_state_for_deferred = app_state.clone();
            cx.spawn(async move |cx| {
                // zed-kask: The kask system does NOT depend on the Zed user.
                // The curator has its own identity (WebID::from_persona(b"curator")),
                // the DB passphrase is username-independent (from the keychain),
                // and the curator's DB path is resolved independently
                // (curator_db_path, not the user's agent path).
                //
                // We use the Zed username if available (for log messages and
                // the user's agent directory), but we do NOT block the kask
                // wiring on it. If the Zed user hasn't resolved, we use a
                // fallback identity ("kask") and proceed immediately.
                let current_user = user_store.read_with(cx, |store, _| store.watch_current_user());
                let (username, agent_name) = if let Some(user) = current_user.borrow().clone() {
                    let username = user.username.to_string();
                    match kask_bridge::agent_name_from_username(&username) {
                        Some(name) => (username, name),
                        None => {
                            log::warn!("Zed username '{username}' sanitized to empty — using fallback 'kask'");
                            ("kask".to_string(), "kask".to_string())
                        }
                    }
                } else {
                    // Zed user not yet resolved — proceed with fallback.
                    // The kask system is fully functional without the Zed user.
                    log::info!("Zed user not yet resolved — proceeding with fallback identity 'kask' for kask wiring");
                    ("kask".to_string(), "kask".to_string())
                };

                log::info!("kask agent name: {agent_name}");

                // zed-kask: D8 — the governed invoker is shared by the
                // board sink, its status reader and the panel. Only native
                // goal decisions use the in-process canonical service below.
                let panel_tool_invoker = std::sync::Arc::new(PanelToolInvoker {
                    mcp_runtime: mcp_runtime_for_panel.clone(),
                    executor: cx.background_executor().clone(),
                    tokio_handle: gpui_tokio::Tokio::handle_async(&*cx),
                });

                // D6: Provision the agent's storage and wire the memory port.
                // `provision_agent` handles first-run setup as lookups and
                // directory creation — no interactive onboarding.
                //
                // The keystore writes to the unified `kask://credentials/*`
                // namespace (same as zed's CredentialsProvider) — one keychain,
                // one namespace. No mirror step needed.
                let kask_settings = cx.update(|cx| kask_bridge::KaskSettings::get_global(cx).clone());
                // The port binds the provider named by the SAME effective chain
                // the MCP children receive (`effective_embedding_model`:
                // models.embedding_model → corpus.embedding_model → code
                // default). The former read — this process's own
                // HKASK_EMBEDDING_MODEL env, else corpus.embedding_model — was a
                // second resolution chain: after the 2026-09-28 migration to
                // OpenRouter/qwen/qwen3-embedding-8b the children requested the
                // new model while the port stayed bound to the old provider,
                // and every embed failed with "cannot use the embedding port
                // bound to …". One chain, one binding. The binding resolves
                // once at startup — a mid-session embedding-provider change
                // still requires a restart (documented in kask-settings.md).
                let embedding_model = kask_settings.effective_embedding_model();
                let embedding_dim = kask_settings.corpus.embedding_dim as usize;
                let username_for_provision = username.clone();
                // The recovery signal the archive retry waits on. The
                // credential sweep fires it on FireNotify; ordinary
                // settings changes do not.
                let archive_recovery_signal =
                    std::sync::Arc::new(tokio::sync::Notify::new());

                let provision_result = cx
                    .background_spawn(async move {
                        kask_bridge::provision_agent(&username_for_provision)
                    })
                    .await;

                // Ensure the host-seeded template registry is completely
                // written before `render_template` (in seeded mode),
                // RealMemoryPort (in-process passage tagging), or MCP server
                // children read from HKASK_TEMPLATE_ROOT.
                template_seed_task.await;
                if let Some(seeded_base) = seeded_template_base_for_deferred {
                    agent::set_template_base_path(seeded_base);
                }

                // zed-kask: no separate per-DB passphrase provisioning —
                // there is ONE passphrase (HKASK_DB_PASSPHRASE, provisioned
                // above via `provision_agent`), and every managed SQLCipher DB
                // (curator, kanban, research) opens with it.

                // Hoisted to the outer scope so the IPC server (started later
                // in the `cx.update` block) can access it. Set inside the
                // `match provision_result` below.
                let mut embedding_port_for_ipc: Option<kask_bridge::LanguageModelEmbeddingPort> = None;
                let mut memory_for_status: Option<std::sync::Arc<kask_bridge::RealMemoryPort>> = None;
                // E4 baseline summary handoff. The recorder opens the store
                // once and fills this slot; the status provider reads the same
                // store's summary on demand without a second database open.
                let baseline_summary =
                    std::sync::Arc::new(kask_bridge::BaselineSummarySlot::new());
                // One registry per process: every opener of the curator DB
                // (memory store, regulation archive, retry) shares one pool.
                let database_registry = kask_bridge::DatabaseRegistry::new();
                // The handles the archive upgrade needs, captured once so the
                // first-pass attempt and the recovery retry share one path.
                let archive_wiring = RegulationArchiveWiring {
                    username: username.clone(),
                    mcp_runtime: mcp_runtime_for_deferred.clone(),
                    cybernetics_loop: cybernetics_loop_for_panel_deferred.clone(),
                    regulation_ledger: regulation_ledger_for_deferred.clone(),
                    skill_outcome_archive: skill_outcome_archive.clone(),
                    feedback_runtime: operator_feedback_runtime.clone(),
                    registry: database_registry.clone(),
                    curator_store: std::sync::Arc::new(std::sync::OnceLock::new()),
                    embedding_dim,
                    memory_life_days: kask_settings.memory.memory_life_days,
                };
                let mut regulation_archive_wired = false;

                match provision_result {
                    Ok(provisioned) => {
                        // `db_path` and `webid` from `provision_agent` are not used —
                        // the curator's DB path is resolved independently by
                        // `curator_db_path()`, and the curator has its own WebID
                        // (`WebID::from_persona(b"curator")`). Only `passphrase`
                        // is needed (for opening the curator DB).
                        let kask_bridge::ProvisionedAgent { db_path: _agent_db_path, passphrase, webid: _user_webid } = provisioned;

                        // One shared curator store set for both consumers:
                        // the regulation archive below and the memory port
                        // constructed after embedding wiring. The handle is
                        // Clone over shared self-healing state, so a
                        // credential-recovery reopen updates both. The open
                        // runs on the background executor like every other
                        // startup DB open.
                        let curator_store_passphrase = passphrase.clone();
                        let curator_store_registry = database_registry.clone();
                        let curator_store_memory_life_days =
                            kask_settings.memory.memory_life_days;
                        let curator_store = cx
                            .background_spawn(async move {
                                kask_bridge::CuratorStoreHandle::open(
                                    &curator_store_passphrase,
                                    embedding_dim,
                                    curator_store_memory_life_days,
                                    curator_store_registry,
                                )
                            })
                            .await;
                        let _ = archive_wiring.curator_store.set(curator_store.clone());

                        // Upgrade the regulation event sinks to the durable
                        // `RegulationArchive` on the curator's curator.db —
                        // the same DB the curator MCP server's `reg_query`
                        // and `curator_algedonic_log` tools read. Before
                        // this, both sinks are `NoopEventSink` (spans
                        // dropped). This wiring stays BEFORE the embedding
                        // credentials check because regulation span
                        // persistence must not depend on embedding
                        // availability. The retry leg is spawned after the
                        // match, so embedding/memory wiring never waits on
                        // it.
                        regulation_archive_wired =
                            upgrade_regulation_archive(cx, &archive_wiring, passphrase.clone())
                                .await;

                        // E4 baseline observation window (snapshots only).
                        // The forecast sensor stays default-off; this passive
                        // tap records the disjoint pre-shadow history the
                        // shadow-calibration seal packet's climatology Brier
                        // reference is computed from. A failed open is logged and surfaced
                        // in curator_status; the loop runs without a baseline sink.
                        {
                            let baseline_registry = database_registry.clone();
                            let baseline_passphrase = passphrase.clone();
                            let baseline_tokio = gpui_tokio::Tokio::handle_async(&*cx);
                            let loop_for_baseline =
                                cybernetics_loop_for_panel_deferred.clone();
                            let baseline_summary_for_task = baseline_summary.clone();
                            cx.spawn(async move |_cx| {
                                let opened = match baseline_tokio
                                    .spawn_blocking(move || {
                                        kask_bridge::BaselineSnapshotStore::open(
                                            &baseline_registry,
                                            &baseline_passphrase,
                                        )
                                    })
                                    .await
                                {
                                    Ok(result) => result,
                                    Err(error) => {
                                        Err(format!("baseline open task failed: {error}"))
                                    }
                                };
                                    match opened {
                                        Ok(store) => {
                                            let store = std::sync::Arc::new(store);
                                            let mut loop_guard =
                                                loop_for_baseline.write().await;
                                            loop_guard.set_baseline_snapshot_sink(store.clone());
                                            baseline_summary_for_task.set_store(store.clone());
                                            log::info!(
                                                "E4 baseline snapshot recorder wired"
                                            );
                                        }
                                        Err(error) => {
                                            let message = format!(
                                                "E4 baseline snapshot recorder unavailable: {error}"
                                            );
                                            baseline_summary_for_task.set_error(message.clone());
                                            log::error!("{message}");
                                        }
                                    }
                                })
                                .detach();
                        }


                        // zed-kask: D8 — F14: embedding credentials (deferred task).
                        // Resolve embedding credentials by reading the API key
                        // from the Zed keychain at the provider's `api_url`.
                        //
                        // When embedding credentials are unavailable, the memory
                        // port is still wired — h_mem writes are pure SQL and
                        // don't need embeddings. Semantic recall (KNN) degrades to
                        // keyword-only, but the curator still has episodic memory
                        // of every conversation. This is the correct degradation:
                        // memory ingestion is safety-critical (the curator must
                        // remember what happened), embeddings are an enhancement.
                        let embedding_port_result = cx.update(|cx| {
                            let http_client = app_state_for_deferred.client.http_client();
                            let tokio_handle = gpui_tokio::Tokio::handle(cx);
                            let embedding_model = embedding_model.clone();
                            // The embedding-side bound on in-flight HTTP calls —
                            // the same `kask.general.max_concurrency` setting that
                            // bounds the chat port's dispatch (wire_kask_inference_stack).
                            let embedding_max_concurrency =
                                kask_settings.general.max_concurrency as usize;
                            let credentials_provider =
                                zed_credentials_provider::global(cx);
                            cx.spawn(async move |cx| {
                                kask_bridge::resolve_embedding_credentials(
                                    &embedding_model,
                                    credentials_provider.as_ref(),
                                    &cx,
                                )
                                .await
                                .map(|credentials| {
                                    kask_bridge::LanguageModelEmbeddingPort::new(
                                        credentials,
                                        http_client,
                                        tokio_handle,
                                        embedding_max_concurrency,
                                    )
                                })
                            })
                        });

                        let embedding_port = embedding_port_result.await;
                        if embedding_port.is_some() {
                            log::info!("hKask embedding port resolved — semantic recall enabled");
                        } else {
                            log::warn!(
                                "hKask embedding port unavailable — memory will be wired WITHOUT embeddings. \
                                 h_mem writes work (pure SQL); semantic recall degrades to keyword-only. \
                                 Remediation: set the embedding provider's API key via Settings → Kask → Data Services."
                            );
                        }

                        // Clone for the IPC server (the other copy goes to
                        // RealMemoryPort below).
                        embedding_port_for_ipc = embedding_port.clone();

                        // zed-kask: D100 item 3 (operator 2026-11-05) — the
                        // private leg's LOCAL embedding port: private-store
                        // chunks and private-context recall queries embed
                        // through this instance ONLY (the local ollama
                        // descriptor; no credentials). Unwired — the
                        // empty-model opt-out, a non-local model string, a
                        // removed descriptor — keeps the keyword-only
                        // degrade, surfaced by the builder.
                        let private_embedding_model =
                            kask_settings.private_inference.embedding_model.clone();
                        let private_embedding_port = kask_bridge::build_private_embedding_port(
                            &private_embedding_model,
                            app_state_for_deferred.client.http_client(),
                            gpui_tokio::Tokio::handle_async(&*cx),
                            kask_settings.general.max_concurrency as usize,
                        );
                        kask_bridge::set_ipc_private_embedding_port(
                            private_embedding_port.clone(),
                        );
                        if private_embedding_port.is_some() {
                            log::info!(
                                "hKask private embedding port wired — private semantic recall \
                                 serves locally (model: {private_embedding_model})"
                            );
                        }

                        // The classifier model for write-time chunk
                        // tagging. The saved Kask setting is authoritative for
                        // this in-process consumer. `HKASK_CLASSIFIER_MODEL`
                        // is the delivery mechanism for child/CLI processes;
                        // reading an inherited value here let a stale startup
                        // environment override a later Settings choice.
                        // Empty/unset degrades tagging to structural-only —
                        // surfaced here once at wiring time, not per turn.
                        let classifier_model =
                            kask_settings.models.classifier_model_for_host();
                        if classifier_model.is_none() {
                            log::warn!(
                                "hKask classifier model not configured — memory chunk tagging degrades to structural-only. \
                                 Remediation: set kask.models.classifier_model (Settings → Kask → Models)."
                            );
                        }

                        // zed-kask: D100 classifier lift (operator ruling
                        // 2026-11-06) — the private leg's LOCAL classifier
                        // model: private-turn chunk tagging runs through
                        // this model only; the configured cloud classifier
                        // never sees private content. Validated at wiring
                        // (`resolve_private_classifier_model`): the empty
                        // opt-out and a refused cloud-prefixed string both
                        // keep the structural-only degrade, surfaced by the
                        // resolver.
                        let private_classifier_model = kask_bridge::resolve_private_classifier_model(
                            kask_settings.private_inference.classifier_model.trim(),
                        );
                        if private_classifier_model.is_some() {
                            log::info!(
                                "hKask private classifier leg wired — private-turn chunk tagging serves locally (model: {})",
                                kask_settings.private_inference.classifier_model.trim()
                            );
                        }

                        // The host-deployed template registry root for
                        // in-process chunk tagging (curator memory ingest).
                        // Resolved by the same rule `mcp_env()` uses to
                        // inject `HKASK_TEMPLATE_ROOT` into MCP server
                        // children — the env var is never set in this
                        // process, so the root is threaded, not read from
                        // env.
                        let template_root = kask_settings.resolved_template_root();

                        // zed-kask: D94 — spec B: keep the embedding port and
                        // model string alive past the RealMemoryPort move for
                        // the affordance injector wiring below (same deferred
                        // task, after the context injector).
                        let (embedding_port_for_affordance, embedding_model_for_affordance) =
                            (embedding_port.clone(), embedding_model.clone());

                        let memory_passphrase = passphrase.clone();
                        let memory_settings = kask_settings.memory.clone();
                        let memory_tokio_handle = gpui_tokio::Tokio::handle_async(&*cx);
                        let memory_registry = database_registry.clone();
                        let memory_curator_store = curator_store.clone();
                        let real_memory_port = cx
                            .background_spawn(async move {
                                kask_bridge::RealMemoryPort::new(
                                    &memory_passphrase,
                                    embedding_model,
                                    embedding_dim,
                                    embedding_port,
                                    private_embedding_port,
                                    private_embedding_model,
                                    classifier_model,
                                    private_classifier_model,
                                    template_root,
                                    memory_settings.consolidation_cadence_secs,
                                    memory_settings.confidence_floor,
                                    memory_settings.forgetting_days,
                                    memory_settings.memory_life_days,
                                    memory_tokio_handle,
                                    memory_curator_store,
                                    memory_registry,
                                )
                            })
                            .await;
                        let real = real_memory_port;
                        // Start the background consolidation timer before
                        // moving the port into the Arc<dyn MemoryPort>.
                        // The timer runs on the tokio runtime and fires
                        // consolidation on the configured cadence,
                        // decoupled from the ingestion path.
                        //
                        // The returned JoinHandle is dropped — in tokio,
                        // dropping a JoinHandle detaches the task (it
                        // continues running). We don't need to await it.
                        if real.start_consolidation_timer().is_some() {
                            log::info!(
                                "hKask consolidation timer started \
                                 (cadence: {}s)",
                                kask_settings.memory.consolidation_cadence_secs
                            );
                        }
                        // Keep a typed handle for the curator context
                        // injector, which calls `recall_context_curator`
                        // (an inherent method on `RealMemoryPort`, not on
                        // the `MemoryPort` trait). The trait-object coercion
                        // below would lose the concrete type.
                        let real_memory_typed: std::sync::Arc<kask_bridge::RealMemoryPort> =
                            std::sync::Arc::new(real);
                        memory_for_status = Some(real_memory_typed.clone());
                        let real_memory: std::sync::Arc<dyn hkask_types::MemoryPort> =
                            real_memory_typed.clone();
                        let bridge = std::sync::Arc::new(
                            kask_bridge::BridgeMemoryPort::new(real_memory.clone()),
                        );
                        agent::set_memory_port(Some(bridge));
                        log::info!(
                            "hKask memory port upgraded to RealMemoryPort \
                             (agent: {agent_name})"
                        );


                        // Set env vars for the curator MCP server so it
                        // reads from the same `agents/curator/curator.db` the
                        // agent writes curator copies to. These are read
                        // by `open_curator_stores` in the curator MCP
                        // server and by `open_curator_semantic` in
                        // `RealMemoryPort::new`.
                        //
                        // `HKASK_CURATOR_DB` — the curator's sovereign DB
                        // path. `HKASK_CURATOR_WEBID` — the curator's
                        // WebID, stashed in a non-global env var that
                        // `mcp_env()` maps to `HKASK_WEBID` only for the
                        // curator server (via the config_env allowlist).
                        // We do NOT set `HKASK_WEBID` here — it's
                        // process-global and would override the identity
                        // of all other MCP servers (condenser,
                        // etc.), which resolve their identity from it in
                        // `transport.rs`.
                        // `HKASK_CURATOR_DB` and `HKASK_CURATOR_WEBID` were initialized
                        // once during single-threaded startup (`bootstrap_kask_process_env_single_threaded`)
                        // before any thread pool spawned (S175-F02: no multi-threaded
                        // `std::env::set_var`). Log the active curator route from
                        // `KaskSettings::resolved_data_dir()` and notify MCP descriptors.
                        let curator_db = kask_settings
                            .resolved_data_dir()
                            .join(hkask_types::agent_paths::agent_db("curator"));
                        let curator_webid = hkask_types::WebID::from_persona(b"curator");
                        log::info!(
                            "Curator env ready — DB: {}, WebID: {}",
                            curator_db.display(),
                            curator_webid.redacted_display(),
                        );
                        // zed-kask: D3 — F15: MCP re-sync (curator server, deferred, Guardrail).
                        cx.update(|cx| sync_kask_mcp_servers(cx));

                        // D11: Wire the context injector now that the real memory port exists.
                        // The injector shares the same memory port as the ingestion path.
                        //
                        // Note: set_context_injector uses OnceLock, so this is a one-shot.
                        // If the user logs out and back in as a different user, the
                        // injector is not re-wired.
                        //
                        // zed-kask: D26 — the agent injector is wired
                        // unconditionally for interface stability, but
                        // recall is curator-scoped (2026-09-28):
                        // `inject_context` returns empty for non-curator
                        // threads, so this wiring performs no injection
                        // for agent threads today. `auto_inject` still
                        // gates the curator injector's recall; tool
                        // warnings live in the system prompt template
                        // (`system_prompt.hbs`).
                        let auto_inject = kask_settings.memory.auto_inject;
                        let injector = std::sync::Arc::new(
                            kask_bridge::BridgeContextInjector::new(
                                real_memory_typed.clone(),
                                kask_settings.memory.recall_limit,
                                kask_settings.memory.recall_min_confidence,
                                auto_inject,
                            ),
                        );
                        agent::set_context_injector(Some(injector));
                        log::info!(
                            "hKask context injector wired (agent: {agent_name}, \
                             auto_inject={auto_inject})"
                        );

                        // zed-kask: D94 — spec B: wire the per-turn
                        // instrument-affordance injector (task-matched
                        // skill candidates at the request tail). The
                        // `kask.affordance.enabled` gate is read per
                        // turn at the call site, so this wiring is
                        // unconditional — an off flag keeps the hook
                        // inert and a settings flip applies without a
                        // restart. OnceLock semantics: a re-run
                        // deferred task drops the second wiring with
                        // a warn.
                        if let Some(embedding_port) = embedding_port_for_affordance {
                            log::info!(
                                "hKask affordance injector wired (gated by \
                                 kask.affordance.enabled; embedding model: \
                                 {embedding_model_for_affordance})"
                            );
                            agent::set_affordance_injector(Some(std::sync::Arc::new(
                                kask_bridge::AffordanceInjector::new(
                                    std::sync::Arc::new(
                                        kask_bridge::PortAffordanceEmbedding::new(
                                            embedding_port,
                                            embedding_model_for_affordance,
                                        ),
                                    ),
                                ),
                            )));
                        } else {
                            log::warn!(
                                "hKask affordance injector not wired — embedding \
                                 port unavailable, so task-matched skill suggestions \
                                 cannot run (semantic memory recall is in the same \
                                 degraded state; remediation is the embedding \
                                 provider's API key)"
                            );
                        }

                        // Wire the memory health source into the cybernetics
                        // loop so it can sense memory growth, low-confidence
                        // accumulation, and memory-life configuration. Without
                        // this, 4 memory regulation loops are blind — their
                        // policy rules (`TripleCount`, `LowConfidenceCount`,
                        // `ConsolidationCandidates`, `MemoryLife`) can never fire
                        // because no signal is produced. This closes the
                        // dead-policy gap.
                        //
                        // The health source is the `RealMemoryPort` itself —
                        // it implements `MemoryHealthSource` by reading from
                        // the curator's `MemoryStore` behind the self-healing
                        // handle. `TripleCount` counts the sheddable tiers
                        // (turn storage + goal events); the additive-by-design
                        // knowledge layer is exempt (algedonic card 33b0eebb,
                        // option (A), 2026-10-18).
                        let memory_health_source: std::sync::Arc<
                            dyn hkask_regulation::MemoryHealthSource,
                        > = real_memory_typed.clone();
                        {
                            let loop_for_health =
                                cybernetics_loop_for_panel_deferred.clone();
                            gpui_tokio::Tokio::spawn(cx, async move {
                                let mut loop_guard = loop_for_health.write().await;
                                loop_guard.set_memory_health_source(memory_health_source);
                            })
                            .detach();
                        }

                        // zed-kask: D87 — wire the experimentation health
                        // source into the cybernetics loop (§P8.9
                        // step 1 — the Layer-A afferent pathway for
                        // the experimentation program). Without this, the
                        // loop is blind to stuck experiments: a
                        // running experiment unresolved past the
                        // stale set point (D-3: 7 days) or at its
                        // declared budget ceiling with no verdict
                        // produces no signal.
                        let experimentation_passphrase = passphrase.clone();
                        let experimentation_registry = database_registry.clone();
                        let experimentation_health_source = cx
                            .background_spawn(async move {
                                kask_bridge::BridgeExperimentationHealthSource::open(
                                    &experimentation_registry,
                                    &experimentation_passphrase,
                                )
                            })
                            .await;
                        match experimentation_health_source {
                            Ok(source) => {
                                let experimentation_source: std::sync::Arc<
                                    dyn hkask_regulation::ExperimentationHealthSource,
                                > = std::sync::Arc::new(source);
                                let loop_for_experimentation =
                                    cybernetics_loop_for_panel_deferred.clone();
                                gpui_tokio::Tokio::spawn(cx, async move {
                                    let mut loop_guard =
                                        loop_for_experimentation.write().await;
                                    loop_guard
                                        .set_experimentation_health_source(experimentation_source);
                                })
                                .detach();
                                log::info!(
                                    "hKask experimentation health source wired — the regulation loop senses stuck experiments (stale set point: 7 days)"
                                );
                            }
                            Err(error) => {
                                // A broken source is not "no deviation"
                                // — warn so an unreadable registry is
                                // distinguishable from a healthy one
                                // (the `.rules` failure-signal rule).
                                log::warn!(
                                    "hKask experimentation health source not wired: {error}"
                                );
                            }
                        }

                        // D11 curator mirror: wire the curator context
                        // injector so the Curator recalls its own
                        // sovereign memory from
                        // `agents/curator/curator.db`). Without this, the
                        // Curator has no automatic recall — it must
                        // call `curator_memory_recall` /
                        // `curator_semantic_search` as tools, which is
                        // the asymmetry this block fixes.
                        let curator_injector = std::sync::Arc::new(
                            kask_bridge::BridgeContextInjector::new_curator(
                                real_memory_typed,
                                kask_settings.memory.recall_limit,
                                kask_settings.memory.recall_min_confidence,
                                auto_inject,
                            )
                            .with_federated_sources(
                                kask_settings.memory.federated_auto_inject,
                                kask_settings.memory.federated_source_ids.clone(),
                                kask_settings.federated_sources_manifest_path(),
                            )
                            .with_recall_exclude_curator_authored(
                                kask_settings.memory.recall_exclude_curator_authored,
                            ),
                        );
                        agent::set_curator_context_injector(Some(curator_injector));
                        log::info!(
                            "hKask curator context injector wired \
                             (agent: {agent_name}, auto_inject={auto_inject}) — \
                             curator will recall from its own sovereign DB; \
                             selected sealed external sources opt in separately; \
                             tool warnings always on"
                        );

                        if !auto_inject {
                            // auto_inject is off — the injectors are wired
                            // (so tool warnings still land) but memory recall
                            // is disabled. Per the .rules trap "Process-global
                            // hooks set at runtime need a startup-failure signal",
                            // the warn names both hooks and their actual state
                            // (wired-but-recall-disabled, not unwired) so the
                            // operator can remediate correctly.
                            log::warn!(
                                "kask.memory.auto_inject is false — \
                                 both the user context injector and the \
                                 curator context injector are wired with \
                                 recall disabled. Tool warnings remain on. \
                                 Set kask.memory.auto_inject true to enable \
                                 memory recall for both agents."
                            );
                        }

                        // zed-kask: D44 — no tool router is wired. The
                        // LazyToolRouter was removed (2026-08-30): the
                        // full registered MCP surface is presented
                        // every turn, the system-prompt visibility
                        // marker names tools hidden by the remaining
                        // filter layers (scope, profile, curator
                        // gating), and the `list_mcp_tools` meta-tool
                        // lets the model enumerate the surface on
                        // demand.
                        // zed-kask: trusted native goal ingress is independent of turn
                        // ingestion, model readiness, and semantic-store availability.
                        if cfg!(feature = "memory-audit") {
                            // The audit measures the scripted workload; the
                            // native goal host would add unrelated background
                            // allocations.
                        } else {
                            let memory_for_goals = memory_for_status.clone();
                            let goal_embedding = embedding_port_for_ipc.clone();
                            let goal_passphrase = passphrase.clone();
                            let goal_registry = database_registry.clone();
                            let goal_assessor_model =
                                kask_settings.models.classifier_model_for_host().unwrap_or_default();
                            let goal_embedding_model = kask_settings.effective_embedding_model();
                            // Managed kata-kanban excludes HKASK_WEBID from its child
                            // env, so bootstrap uses this canonical process default.
                            // Pinned by mcp_created_goal_closes_from_distinct_native_session.
                            // The projection-store read rides the same background
                            // closure: a store that is down re-attempts its open there.
                            let goal_host = cx
                                .background_spawn(async move {
                                    kask_bridge::GoalHost::open(
                                        hkask_types::WebID::anonymous(),
                                        &goal_passphrase,
                                        &goal_registry,
                                        memory_for_goals.as_ref().and_then(|memory| {
                                            match memory.goal_projection_store() {
                                                Ok(store) => Some(store),
                                                Err(error) => { log::warn!("Goal projection unavailable: {error}"); None }
                                            }
                                        }),
                                        |messages, model| Box::pin(async move {
                                            let port = kask_bridge::global_inference_port().ok_or_else(|| hkask_types::InferenceError::Generation("Goal assessor inference unavailable".into()))?;
                                            port.generate_with_messages(&messages, &hkask_types::template::LLMParameters::default(), Some(&model), None).await
                                        }),
                                        move |model, passage, dimensions| {
                                            let port = goal_embedding.clone();
                                            Box::pin(async move {
                                                let port = port.ok_or_else(|| hkask_types::EmbeddingGenerationError::NotConfigured("goal recall embedding unavailable".into()))?;
                                                port.embed_with_dimensions(&model, &[passage], Some(dimensions)).await
                                            })
                                        },
                                        goal_assessor_model,
                                        goal_embedding_model,
                                        embedding_dim as u32,
                                    )
                                })
                                .await;
                            match goal_host {
                                Ok(host) => {
                                    let host = std::sync::Arc::new(host);
                                    agent::set_native_goal_host(Some(host.clone()));
                                    if kask_settings.curator.always_on {
                                        gpui_tokio::Tokio::spawn(cx, async move { host.run().await; }).detach();
                                    } else {
                                        log::warn!("Goal drainer disabled by kask.curator.always_on=false; native closure remains available and pending work is retained");
                                    }
                                }
                                Err(error) => log::warn!("Native goal host not configured: {error}"),
                            }
                        }
                    }
                    Err(e) => {
                        log::warn!(
                            "Failed to provision agent storage for {agent_name}: {e}"
                        );
                    }
                }

                // zed-kask: R5c — the archive upgrade runs once above; when
                // the credential plane was wedged at boot it did not land.
                // The retry is keyed on the sweep's recovery signal and runs
                // in its own task, so the rest of this deferred block
                // (embedding/memory wiring) never waits on it.
                if !regulation_archive_wired {
                    spawn_regulation_archive_retry(
                        cx,
                        archive_wiring.clone(),
                        archive_recovery_signal.clone(),
                    );
                }

                // D1/D3: Model-dependent kask wiring.
                //
                // This block was originally in the synchronous startup, but
                // moved here because LanguageModelRegistry::default_model()
                // returns None until the model registry has a default model. Running it at
                // startup left all OnceLock-based hooks (skill execution,
                // panel tool invoker, scoped inference, regulation status,
                // thread condenser) unwired when no model was configured at
                // startup — the "Process-global hooks set at runtime need a
                // startup-failure signal" trap from .rules.
                //
                let kask_settings = cx.update(|cx| kask_bridge::KaskSettings::get_global(cx).clone());

                // Sync model-dependent wiring (inside cx.update).
                let inference_wiring = cx.update(|cx| {
                    // ── Panel + curator wiring: unconditional ─────────────────
                    //
                    // The curator is always_on by default (KaskCuratorSettings::
                    // default().always_on == true). The panel tool invoker and
                    // regulation status don't need an inference model at all —
                    // they only need the mcp_runtime and the cybernetics loop /
                    // ledger. The curator session factory uses the same
                    // LazyInferencePort as the skill execution: when no model
                    // is resolved, curator turns return a clear error with
                    // remediation guidance; when the model resolves, the lazy
                    // port is swapped in and curator turns route through it.
                    // Status reads the board even when curator memory could not
                    // open; memory health remains attached when available.
                    // One board sink serves status reads, CyberneticsLoop
                    // alerts, and MetacognitionLoop skill-feedback alerts.
                    let board = std::sync::Arc::new(kask_bridge::BoardAlertEscalationSink::new(
                        panel_tool_invoker.clone(),
                    ));
                    let mut status_provider = kask_bridge::BridgeMetacognitionProvider::new(
                        metacognition_loop_for_deferred.clone(),
                    )
                    .with_regulation_enabled(kask_settings.curator.always_on)
                    .with_board(board.clone(), cx.background_executor().clone())
                    .with_tokio_handle(gpui_tokio::Tokio::handle_async(&*cx))
                    .with_baseline_summary_source(baseline_summary.clone());
                    if let Some(memory) = memory_for_status.clone() {
                        status_provider = status_provider.with_memory_port(memory);
                    }
                    agent::set_metacognition_provider(Some(std::sync::Arc::new(status_provider)));


                    // zed-kask: D8 — algedonic alerts land on the "Algedonic
                    // review" kanban board through the same governed channel
                    // the panels use, handed in here rather than read from a
                    // global.
                    let board_sink: std::sync::Arc<dyn hkask_regulation::AlertEscalationSink> = board;
                    let board_sink_for_cybernetics = board_sink.clone();
                    let cybernetics_loop_for_board = cybernetics_loop_for_panel_deferred.clone();
                    gpui_tokio::Tokio::spawn(cx, async move {
                        cybernetics_loop_for_board
                            .write()
                            .await
                            .set_alert_escalation_sink(Some(board_sink_for_cybernetics));
                    })
                    .detach();
                    metacognition_loop_for_deferred
                        .set_alert_escalation_sink(Some(board_sink));
                    log::info!("hKask algedonic alerts wired to the Gemba walk kanban board");
                    hkask_tool_invoker::set_tool_invoker(Some(panel_tool_invoker));
                    log::info!(
                        "Kask panel tool invoker wired \
                         (panel calls route through the governed MCP runtime)"
                    );

                    // D8: the condenser serves ingestion-time tool-result
                    // compression only. Compaction planning runs its own
                    // deterministic pre-shrink in-process (`kask_compaction`)
                    // and does not consult this hook.
                    let condenser_settings = &kask_settings.condenser;
                    let condenser = std::sync::Arc::new(kask_bridge::BridgeThreadCondenser::new(
                        &condenser_settings.profile,
                        condenser_settings.auto_compress_tool_results,
                    ));
                    agent::set_thread_condenser(Some(condenser));
                    log::info!(
                        "hKask tool-result ingestion compression wired (profile: {}, automatic: {})",
                        condenser_settings.profile,
                        condenser_settings.auto_compress_tool_results
                    );

                    if kask_settings.memory.auto_inject {
                        log::info!("hKask context injection enabled — injector will be wired after agent resolves");
                    } else {
                        log::info!("hKask context injection disabled (kask.memory.auto_inject = false)");
                    }

                    // ── Inference stack wiring: model-gated, retried on
                    // registry events ──
                    //
                    // `wire_kask_inference_stack` returns `NotWired` when no explicit
                    // user-configured model resolves yet (provider
                    // credentials still loading at deferred-task time). The
                    // no-op fallback below holds the socket, and the
                    // model-resolved re-wire subscription (armed after this
                    // update block) wires the real stack mid-session —
                    // previously this wiring was one-shot, so a model that
                    // resolved after startup left the no-op server in place
                    // for the whole session. The re-wire retries the explicitly configured
                    // model on later registry events, without substituting a
                    // provider-selected fallback.
                    let inference_wiring = wire_kask_inference_stack(
                        &kask_settings,
                        &cybernetics_loop_for_panel_deferred,
                        embedding_port_for_ipc.clone(),
                        mcp_runtime_for_deferred.clone(),
                        kask_mcp_restart_env_for_deferred.clone(),
                        kask_mcp_launch_pass_for_deferred.clone(),
                        cx,
                    );
                    if matches!(inference_wiring, InferenceStackWiring::NotWired) {



                        // No default model in the registry at this point in
                        // the deferred task. Only the inference stack is
                        // gated on the model — the panel invoker, condenser,
                        // and curator wiring above are unconditional, so
                        // they are not listed here.
                        //
                        // The inference IPC server is still started (with a
                        // `NoModelInferencePort`) so MCP server child processes
                        // receive `HKASK_INFERENCE_SOCKET` and route inference
                        // through this bridge rather than falling back to
                        // `MediaRouter::from_env()`. That fallback reads from
                        // the `kask://credentials/*` keychain namespace, which
                        // may not have the key if the operator hasn't configured
                        // it via the settings UI. Without the IPC server, MCP
                        // servers silently failed with "API key not configured" —
                        // an error operators could not trace to the missing socket.
                        // The `NoModelInferencePort` returns a clear diagnostic so
                        // the failure mode is visible and actionable.
                        log::warn!(
                            "No default LanguageModel configured at deferred-task time — the kask \
                             inference stack (real inference port, inference IPC server, regulation \
                             health source) is not wired by this task. A no-op IPC server holds the \
                             socket so MCP servers route through the bridge and get a diagnostic \
                             error instead of falling back to an empty keychain. The model-resolved \
                             re-wire task armed below will wire the real stack as soon as the \
                             registry reports a default model. Remediation: configure a default \
                             LanguageModel in Settings → or sign in to your model provider."
                        );

                        // Start the IPC server with a no-op inference port so
                        // `INFERENCE_SOCKET_PATH` is set and MCP servers connect
                        // to the bridge. The embedding port IS passed here —
                        // embeddings use a separate provider (Ollama) with
                        // separate credentials, so they work even when no chat
                        // model is configured. Without this, corpus embedding
                        // calls fail with "embedding port not configured" when
                        // the no-model fallback path runs.
                        //
                        // zed-kask: P7h — publish the same establishment deadline
                        // the real wiring publishes (`wire_kask_inference_stack`
                        // sets it from the same setting), so
                        // `HKASK_INFERENCE_TIMEOUT_SECS` is identical across
                        // the no-op→real port swap. Without this the re-wire's
                        // timeout set changed the env map a second time and the
                        // env-diff restart logic restarted every child even
                        // with the socket path stable.
                        kask_bridge::set_inference_timeout_secs(
                            kask_settings.general.inference_timeout_secs,
                        );
                        let no_model_port: std::sync::Arc<dyn hkask_types::InferencePort> =
                            std::sync::Arc::new(kask_bridge::NoModelInferencePort);
                        match kask_bridge::InferenceIpcServer::start(
                            no_model_port,
                            embedding_port_for_ipc.clone(),
                            cx,
                        ) {
                            Ok(ipc_server) => {
                                let socket_path =
                                    ipc_server.socket_path().to_string_lossy().to_string();
                                kask_bridge::set_inference_socket_path(&socket_path);
                                log::info!(
                                    "hKask inference IPC server started (no-op port) at {socket_path} — \
                                     MCP servers will route through the bridge and receive a \
                                     diagnostic error until a default model is configured"
                                );
                                // See the matching binding site above: the server is kept
                                // alive by its detached task, and the socket is
                                // intentionally leaked (no `Drop` impl).
                                let _ipc_server = ipc_server;
                                sync_kask_mcp_servers(cx);
                                sync_kask_mcp_runtime_servers(
                                    mcp_runtime_for_deferred.clone(),
                                    kask_mcp_restart_env_for_deferred.clone(),
                                    kask_mcp_launch_pass_for_deferred.clone(),
                                    cx,
                                );
                            }
                            Err(e) => {
                                log::warn!(
                                    "Failed to start inference IPC server (no-op port): {e} — \
                                     MCP servers will fall back to MediaRouter (media-only)"
                                );
                            }
                        }
                    }

                    inference_wiring
                });

                // ── Model-resolved inference-stack re-wire ──────────────────
                //
                // The attempt above is one-shot: when the registry had no
                // default model at deferred-task time, the real inference
                // stack stayed unwired for the whole session and the
                // regulation loop's `InferenceModelAvailable` sensor
                // reported a model outage (correctly) until the next
                // restart — live-observed 2026-08-30. This subscription
                // closes the gap: it retries the wiring on model-registry
                // events and latches on SUCCESS, not on attempt — an event
                // can fire while provider credentials are still loading,
                // and latching on a failed attempt would reproduce the
                // one-shot gap one level up. On success the new IPC server
                // takes over the socket path (D8:
                // `set_inference_socket_path` is re-settable for exactly
                // this scenario) and both MCP server paths are re-synced
                // inside the wiring function.
                //
                // The re-wire stays armed until a user-configured model resolves.
                if matches!(inference_wiring, InferenceStackWiring::NotWired) {
                    let registry =
                        cx.update(|cx| language_model::LanguageModelRegistry::global(cx));
                    let rewire_wired =
                        std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let cybernetics_loop_for_rewire = cybernetics_loop_for_panel_deferred.clone();
                    let embedding_port_for_rewire = embedding_port_for_ipc.clone();
                    let mcp_runtime_for_rewire = mcp_runtime_for_deferred.clone();
                    let restart_env_for_rewire = kask_mcp_restart_env_for_deferred.clone();
                    let launch_pass_for_rewire = kask_mcp_launch_pass_for_deferred.clone();
                    cx.subscribe(
                        &registry,
                        move |_, event: &language_model::Event, cx| {
                            if !matches!(
                                event,
                                language_model::Event::DefaultModelChanged
                                    | language_model::Event::ProviderStateChanged(_)
                                    | language_model::Event::AddedProvider(_)
                                    | language_model::Event::ProvidersChanged
                            ) {
                                return;
                            }
                            // The latch check, the wiring, and the latch store
                            // all run synchronously on the main thread, so a
                            // later event cannot race a successful re-wire.
                            if rewire_wired.load(std::sync::atomic::Ordering::SeqCst) {
                                return;
                            }
                            // Live settings, not a deferred-task snapshot: the
                            // operator may select or clear a model mid-session.
                            let live_kask_settings =
                                kask_bridge::KaskSettings::get_global(cx).clone();
                            if matches!(
                                wire_kask_inference_stack(
                                    &live_kask_settings,
                                    &cybernetics_loop_for_rewire,
                                    embedding_port_for_rewire.clone(),
                                    mcp_runtime_for_rewire.clone(),
                                    restart_env_for_rewire.clone(),
                                    launch_pass_for_rewire.clone(),
                                    cx,
                                ),
                                InferenceStackWiring::WiredToConfigured
                            ) {
                                rewire_wired.store(true, std::sync::atomic::Ordering::SeqCst);
                                log::info!(
                                    "hKask inference stack wired by the model-resolved \
                                     re-wire task — the no-op IPC fallback has been \
                                     replaced"
                                );
                            }
                        },
                    )
                    .detach();
                    log::info!(
                        "hKask inference-stack re-wire task armed — waiting for \
                         an explicit model selection"
                    );
                }

                // The actuator for the wedged-portal class (cards 810bf6af /
                // fec4e7c7): when the startup credential sweep hit a transient
                // keychain failure, no registry event ever re-reads on its
                // own. This sweep probes the portal on a bounded backoff and
                // re-fires the credential loads once it answers again.
                cx.update(|cx| {
                                    arm_startup_credential_recovery(cx, archive_recovery_signal.clone())
                                });

                // Launch MCP servers via McpRuntime for app-global metered
                // dispatch (call metering + regulation spans). These instances
                // serve the skill execution, the kask panel, AND the agent's
                // tool surface.
                //
                // zed-kask (2026-08-29): the per-project ContextServerStore no
                // longer launches kask servers — the runtime is the single
                // spawn authority (invariant I1). The prior dual-instance
                // design (store instances for the agent + runtime instances
                // for the panel) shipped keyless per-project duplicates and
                // crash-looping churn; the agent's tools now route through
                // `agent::set_kask_tool_source`.
                if !servers_to_start_clone.is_empty() {
                    // Build env + record baseline on the foreground
                    // (`kask_server_env` needs `AsyncApp`, not `Send`). The
                    // tokio-dependent `start_server_with_env` is dispatched
                    // through `Tokio::spawn` below — the reactor
                    // is entered on the worker thread, so no foreground `enter()`
                    // guard is held across awaits. The earlier `let _tokio_guard
                    // = ...enter()` held-across-awaits form was the `.rules`
                    // "background_spawn of tokio-dependent futures" trap: a
                    // second overlapping `cx.spawn` (e.g. the settings-change
                    // restart observer) would acquire a second `EnterGuard`,
                    // interleave at await points, and panic with "EnterGuard
                    // values dropped out of order". Do NOT move this loop to
                    // `cx.background_spawn` — GPUI's background executor has no
                    // tokio reactor (see .rules).
                    // zed-kask: hang-audit Pr3 — one sweep per launch pass:
                    // each distinct credential URL is read from the keychain
                    // once for all servers in this pass (the shared
                    // `HKASK_DB_PASSPHRASE` alone was read once per server).
                    let credential_sweep = kask_bridge::CredentialSweep::new();
                    for server_id in &servers_to_start_clone {
                        let server = kask_bridge::BUILT_IN_MCP_SERVERS
                            .iter()
                            .find(|server| server.id == server_id.as_str())
                            .expect("startup server IDs come from the canonical catalog");
                        let mcp_env = kask_server_env(server_id, &credential_sweep, cx).await;
                        // Record the env baseline BEFORE starting so the
                        // settings-change restart observer can diff against it
                        // (an empty baseline = not yet launched = no-op). On
                        // start failure the baseline is dropped (inside the
                        // `Tokio::spawn` below) so a later settings change retries.
                        kask_mcp_restart_env_for_deferred
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(server_id.clone(), mcp_env.clone());
                        let runtime = mcp_runtime_for_deferred.clone();
                        let restart_env = kask_mcp_restart_env_for_deferred.clone();
                        let server_id_owned = server_id.to_string();
                        gpui_tokio::Tokio::spawn(cx, async move {

                            match runtime
                                .start_server_with_env_and_args(
                                    &server_id_owned,
                                    server.binary,
                                    server.args,
                                    mcp_env,
                                )
                                .await
                            {
                                Ok(()) => log::info!(
                                    "Kask MCP server '{server_id_owned}' started (McpRuntime)"
                                ),
                                Err(e) => {
                                    // The binary-path hint is only right when the
                                    // binary itself failed to spawn; credential
                                    // and handshake failures mean it ran
                                    // (2026-12-06 wedged-keychain incident).
                                    let binary_hint = if e.warrants_binary_path_hint() {
                                        format!(
                                            " \n                                         — set HKASK_MCP_{}_BIN to the binary path",
                                            server_id_owned.to_uppercase()
                                        )
                                    } else {
                                        String::new()
                                    };
                                    log::warn!(
                                        "Kask MCP server '{server_id_owned}' failed to start: {e}{binary_hint}"
                                    );
                                    restart_env
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .remove(&server_id_owned);
                                }
                            }
                        })
                        .detach();
                    }
                }
                // zed-kask: D45 — the launch-pass-complete latch. The
                // settings-change observer's load path (start a loaded server
                // with no baseline) is gated on this: before the latch, "no
                // baseline" means the launch pass has not decided yet, and an
                // observer-side start could race the launch loop with an env
                // computed before the inference socket exists (the
                // socketless-server defect class). After the latch, a loaded
                // no-baseline server is a genuine load transition or a failed
                // start being retried. Set unconditionally — an empty
                // `servers_to_start` (everything toggled off) is still a
                // completed pass, and later toggle-ons must work.
                kask_mcp_launch_pass_for_deferred
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }).detach();
        }

        // zed-kask does not initialize upstream Zed's in-app updater. Its Linux
        // installer writes `zed*.app` bundles into `~/.local` and can replace
        // the user's real Zed installation. Updates are CLI-installer-only.
        watcher_debug::init(app_state.clone(), cx);
        dap_adapters::init(cx);
        let reliability_session_id = app_state.session.read(cx).id().to_owned();
        reliability::init(
            client.clone(),
            app_state.workspace_store.clone(),
            context_server_health_source_for_poller,
            mcp_runtime_for_startup,
            &reliability_session_id,
            cx,
        );
        extension_host::init(
            extension_host_proxy.clone(),
            app_state.fs.clone(),
            app_state.client.clone(),
            app_state.managed_resources.clone(),
            cx,
        );

        theme_settings::init(theme::LoadThemes::All(Box::new(Assets)), cx);
        eager_load_active_theme_and_icon_theme(fs.clone(), cx);
        theme_extension::init(
            extension_host_proxy,
            ThemeRegistry::global(cx),
            cx.background_executor().clone(),
        );
        command_palette::init(cx);
        // zed-kask: D117 — copilot_chat and copilot_ui removed.
        language_model::init(cx);
        RefreshLlmTokenListener::register(
            app_state.client.clone(),
            app_state.user_store.clone(),
            cx,
        );
        language_models::init(app_state.user_store.clone(), app_state.client.clone(), cx);
        zed::telemetry_log::init(cx);
        edit_prediction_ui::init(cx);
        web_search::init(cx);
        // zed-kask: D121 — Zed Cloud web_search_providers removed (research MCP server provides web_search).
        snippet_provider::init(cx);
        edit_prediction_registry::init(app_state.client.clone(), app_state.user_store.clone(), cx);
        let prompt_builder = PromptBuilder::load(app_state.fs.clone(), stdout_is_a_pty(), cx);
        agent_ui::init(
            app_state.fs.clone(),
            prompt_builder,
            app_state.languages.clone(),
            is_new_install,
            false,
            cx,
        );
        // zed-kask: D18 — agent_ui owns the rendering seam, not the viz
        // implementation; register the composed renderer at startup.
        agent_ui::set_media_block_renderer_factory(hkask_viz_core::block_renderer);
        // Wire the worktree spawner when an AgentPanel is created. The
        // spawner is process-global (Mutex-based, re-settable) so the IPC
        // server's GPUI-side task can read it when a `CreateWorktreeThread`
        // request arrives. When the panel is dropped (workspace closed), the
        // spawner is cleared so the MCP server falls back to in-memory spawn.
        cx.observe_new(|_panel: &mut AgentPanel, window, cx| {
            let Some(window) = window else {
                log::warn!("AgentPanel created without a window — worktree spawner not wired");
                return;
            };
            let window_handle = window.window_handle();
            let spawner: Arc<dyn kask_bridge::WorktreeSpawner> =
                Arc::new(AgentPanelWorktreeSpawner {
                    panel: cx.entity().downgrade(),
                    window: window_handle,
                });
            kask_bridge::set_worktree_spawner(Some(spawner));
            // Clear the spawner when the panel is dropped.
            let weak_panel = cx.entity().downgrade();
            cx.spawn(async move |_this, cx| {
                while weak_panel.upgrade().is_some() {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                }
                kask_bridge::set_worktree_spawner(None);
            })
            .detach();
        })
        .detach();
        composition_panel::init(cx);
        kanban_panel::init(cx);
        media_panel::init(cx);
        nostr_panel::init(cx);
        scenarios_panel::init(cx);
        zed::watch_user_agents_md(app_state.fs.clone(), cx);

        // D1/D3: Model-dependent kask wiring lives in the deferred task:
        //
        // The panel/curator/condenser hooks are unconditional in its
        // `inference_wiring` block; the inference stack (real inference
        // port, inference IPC server, regulation health source) is
        // model-gated — `wire_kask_inference_stack` defers while
        // `LanguageModelRegistry::default_model()` is still `None` (the
        // registry populates from settings.json, not cloud auth), and the
        // model-resolved re-wire completes it on registry events.
        //
        // zed-kask: D1/D3/D6/D8 — F20: deferred task (kask hooks:
        // memory_port, thread_condenser, tool_invoker, context_injector,
        // curator_context_injector).

        // zed-kask: D114 — repl/notebook/journal crates removed.
        recent_projects::init(cx);

        load_embedded_fonts(cx);
        #[cfg(target_os = "linux")]
        prewarm_fonts(cx);

        editor::init(cx);
        image_viewer::init(cx);
        diagnostics::init(cx);

        workspace::init(app_state.clone(), cx);
        ui_prompt::init(cx);

        go_to_line::init(cx);
        file_finder::init(cx);
        tab_switcher::init(cx);
        outline::init(cx);
        call_hierarchy::init(cx);
        project_bookmarks::init(cx);
        project_symbols::init(cx);
        project_panel::init(cx);
        outline_panel::init(cx);
        tasks_ui::init(cx);
        snippets_ui::init(cx);
        // zed-kask: D90 — collab/channel init removed.
        search::init(cx);
        lsp_locations::init(cx);
        cx.set_global(workspace::PaneSearchBarCallbacks {
            setup_search_bar: |languages, toolbar, window, cx| {
                let search_bar = cx.new(|cx| search::BufferSearchBar::new(languages, window, cx));
                toolbar.update(cx, |toolbar, cx| {
                    toolbar.add_item(search_bar, window, cx);
                });
            },
            wrap_div_with_search_actions: search::buffer_search::register_pane_search_actions,
        });
        vim::init(cx);
        terminal_view::init(cx);
        encoding_selector::init(cx);
        language_selector::init(cx);
        line_ending_selector::init(cx);
        lsp_command_selector::init(cx);
        toolchain_selector::init(cx);
        theme_selector::init(cx);
        settings_profile_selector::init(cx);
        language_tools::init(cx);
        // zed-kask: D90 — upstream chained this inside the deleted collab_ui
        // crate's init; without it no TitleBar mounts and the workspace renders
        // without a title bar or the application (File/App) menus.
        title_bar::init(cx);
        git_ui::init(cx);
        git_ui::set_nostr_git_push_hook(
            Arc::new(|event, cx| {
                kask_bridge::announce_git_state_on_push(
                    event.repo_address,
                    event.remote_name,
                    event.head_branch,
                    event.refs,
                    cx,
                );
            }),
            cx,
        );
        // zed-kask: D116 — feedback crate removed.
        markdown_preview::init(cx);
        tabular_data_preview::init(cx);
        svg_preview::init(cx);
        // zed-kask: D123 — onboarding removed.
        settings_ui::init(cx);
        keymap_editor::init(cx);
        extensions_ui::init(cx);
        edit_prediction::init(cx);
        json_schema_store::init(cx);
        which_key::init(cx);

        cx.observe_global::<SettingsStore>({
            let http = app_state.client.http_client();
            let client = app_state.client.clone();
            move |cx| {
                for &mut window in cx.windows().iter_mut() {
                    let background_appearance = cx.theme().window_background_appearance();
                    window
                        .update(cx, |_, window, _| {
                            window.set_background_appearance(background_appearance)
                        })
                        .ok();
                }

                cx.set_text_rendering_mode(
                    match WorkspaceSettings::get_global(cx).text_rendering_mode {
                        settings::TextRenderingMode::PlatformDefault => {
                            gpui::TextRenderingMode::PlatformDefault
                        }
                        settings::TextRenderingMode::Subpixel => gpui::TextRenderingMode::Subpixel,
                        settings::TextRenderingMode::Grayscale => {
                            gpui::TextRenderingMode::Grayscale
                        }
                    },
                );

                let new_host = &client::ClientSettings::get_global(cx).server_url;
                if &http.base_url() != new_host {
                    http.set_base_url(new_host);
                    if client.status().borrow().is_connected() {
                        client.reconnect(&cx.to_async());
                    }
                }
            }
        })
        .detach();
        app_state.languages.set_theme(cx.theme().clone());
        cx.observe_global::<GlobalTheme>({
            let languages = app_state.languages.clone();
            move |cx| {
                languages.set_theme(cx.theme().clone());
            }
        })
        .detach();
        telemetry::event!(
            "Settings Changed",
            setting = "theme",
            value = cx.theme().name.to_string()
        );
        telemetry::event!(
            "Settings Changed",
            setting = "keymap",
            value = BaseKeymap::get_global(cx).to_string()
        );
        telemetry.flush_events().detach();

        load_user_themes_in_background(fs.clone(), cx);
        watch_themes(fs.clone(), cx);
        #[cfg(debug_assertions)]
        watch_languages(fs.clone(), app_state.languages.clone(), cx);

        let menus = app_menus(cx);
        cx.set_menus(menus);

        initialize_workspace(app_state.clone(), cx);

        #[cfg(all(feature = "memory-audit", target_os = "linux"))]
        if audit_workspace.is_some() {
            memory_audit::bind_cycles(cx, args.memory_audit_batch);
        }

        cx.activate(true);

        cx.spawn({
            let client = app_state.client.clone();
            async move |cx| authenticate(client, cx).await
        })
        .detach_and_log_err(cx);

        let urls: Vec<_> = args
            .paths_or_urls
            .iter()
            .chain(audit_workspace.iter())
            .map(|arg| parse_url_arg(arg))
            .collect();

        // Check if any diff paths are directories to determine diff_all mode
        let diff_all_mode = args
            .diff
            .chunks(2)
            .any(|pair| Path::new(&pair[0]).is_dir() || Path::new(&pair[1]).is_dir());

        let diff_paths: Vec<[String; 2]> = args
            .diff
            .chunks(2)
            .map(|chunk| [chunk[0].clone(), chunk[1].clone()])
            .collect();

        if !urls.is_empty() || !diff_paths.is_empty() {
            open_listener.open(RawOpenRequest {
                urls,
                diff_paths,
                wsl: None,
                diff_all: diff_all_mode,
                dev_container: false,
                ..Default::default()
            })
        }

        let (current_session_id, last_session_id) = {
            let session = app_state.session.read(cx);
            (
                session.id().to_owned(),
                session.last_session_id().map(|id| id.to_owned()),
            )
        };

        let initial_request = open_rx
            .try_recv()
            .ok()
            .and_then(|request| OpenRequest::parse(request, cx).log_err());
        let runs_full_restore = initial_request
            .as_ref()
            .is_none_or(|request| request.is_focus_app_only());
        let restore_task = match initial_request {
            Some(request) if request.is_focus_app_only() => cx.spawn({
                let app_state = app_state.clone();
                async move |cx| {
                    if let Err(e) = restore_or_create_workspace(app_state, cx).await {
                        fail_to_open_window_async(e, cx)
                    }
                }
            }),
            Some(request) => {
                let restore_wait = cx.background_executor().timer(STARTUP_RESTORE_WAIT);
                open_startup_request(request, app_state.clone(), restore_wait, cx)
            }
            None => cx.spawn({
                let app_state = app_state.clone();
                async move |cx| {
                    if let Err(e) = restore_or_create_workspace(app_state, cx).await {
                        fail_to_open_window_async(e, cx)
                    }
                }
            }),
        };

        let (first_window_tx, first_window_rx) = oneshot::channel::<()>();
        let first_window_tx = Rc::new(RefCell::new(Some(first_window_tx)));
        let _first_window_subscription = cx.observe_new::<MultiWorkspace>(move |_, _, _| {
            if runs_full_restore && let Some(tx) = first_window_tx.borrow_mut().take() {
                tx.send(()).ok();
            }
        });

        let restore_finished = cx.background_spawn(restore_task).shared();

        cx.spawn({
            let db = workspace::WorkspaceDb::global(cx);
            let restore_finished = restore_finished.clone();
            async move |_cx| {
                restore_finished.await;
                db.garbage_collect_workspaces(
                    fs.as_ref(),
                    &current_session_id,
                    last_session_id.as_deref(),
                )
                .await
            }
        })
        .detach_and_log_err(cx);

        let app_state = app_state.clone();

        cx.spawn(async move |cx| {
            let _first_window_subscription = _first_window_subscription;
            let first_window_placed = first_window_rx.shared();
            while let Some(urls) = open_rx.next().await {
                // On a macOS cold launch, `zed <path>` arrives here after startup already
                // began restoring the session, so wait for a restored window to exist before
                // matching. Otherwise this open sees no windows and spawns a redundant one (#61346).
                futures::select_biased! {
                    _ = restore_finished.clone() => {}
                    _ = first_window_placed.clone() => {}
                }
                cx.update(|cx| {
                    if let Some(request) = OpenRequest::parse(urls, cx).log_err() {
                        handle_open_request(request, app_state.clone(), cx);
                    }
                });
            }
        })
        .detach();
    };

    if hosted {
        let handle = app.run_embedded(on_launch);
        HOSTED_APPLICATION_HANDLE.with(|slot| *slot.borrow_mut() = Some(handle));
    } else {
        app.run(on_launch);
    }
}

// ── Kask MCP single-spawn authority ────────────────────────────────────────
//
// zed-kask: D3 — the governed McpRuntime owns kask child processes and
// supplies their tools to the agent through set_kask_tool_source. The
// ContextServerStore must not launch duplicate, keyless per-project children.

/// Which model the inference stack was wired to — the re-wire's latch input.
enum InferenceStackWiring {
    /// No explicit user-configured model resolved; nothing was wired.
    NotWired,
    /// The stack runs an explicitly configured model.
    WiredToConfigured,
}

/// Wire the kask inference stack from the resolved default model: the real
/// `LanguageModelInferencePort`, the inference IPC server (replacing any
/// no-op fallback server started earlier), and the regulation health source.
///
/// Returns `InferenceStackWiring::NotWired` when no explicitly configured
/// model resolves yet. The deferred task arms the model-resolved re-wire
/// subscription for that outcome and retries on registry events until the
/// configured model resolves. No provider-selected fallback is substituted.
fn wire_kask_inference_stack(
    kask_settings: &kask_bridge::KaskSettings,
    cybernetics_loop: &std::sync::Arc<tokio::sync::RwLock<hkask_regulation::CyberneticsLoop>>,
    embedding_port: Option<kask_bridge::LanguageModelEmbeddingPort>,
    mcp_runtime: std::sync::Arc<hkask_mcp::McpRuntime>,
    restart_env: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, hkask_types::ServerEnv>>,
    >,
    launch_pass_complete: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cx: &mut gpui::App,
) -> InferenceStackWiring {
    let model_registry = language_model::LanguageModelRegistry::read_global(cx);
    let async_cx = cx.to_async();
    // `kask.models.default_model` is the explicit Kask choice. When it is
    // empty, the user's explicit agent model is the only acceptable
    // alternative; a provider-selected fallback is never substituted.
    let kask_default = kask_settings.models.default_model.trim();
    let inference_model: std::sync::Arc<language_model::LanguageModel> = if kask_default.is_empty()
    {
        match model_registry.default_model() {
            Some(model) => std::sync::Arc::new(model),
            None => return InferenceStackWiring::NotWired,
        }
    } else {
        match kask_bridge::resolve_model_names(model_registry, &[kask_default.to_string()], cx)
            .0
            .into_values()
            .next()
        {
            Some(model) => {
                log::info!(
                    "hKask inference using kask.models.default_model: {}",
                    kask_default
                );
                model
            }
            None => {
                log::warn!(
                    "kask.models.default_model '{}' could not be resolved \
                         from LanguageModelRegistry — inference stays unwired",
                    kask_default
                );
                return InferenceStackWiring::NotWired;
            }
        }
    };

    let inference_timeout =
        std::time::Duration::from_secs(kask_settings.general.inference_timeout_secs);
    // Publish the server's establishment deadline so IPC clients (child MCP
    // server processes) can align their read timeout with it. Without this,
    // the client's independent 120s read deadline fires before the server's
    // 300s establishment deadline, closing the socket mid-flight; the
    // server's later response write then hits `BrokenPipe`, producing a warn
    // storm that blames the IPC layer for what was a self-inflicted
    // cancellation. See `INFERENCE_TIMEOUT_ENV`.
    kask_bridge::set_inference_timeout_secs(kask_settings.general.inference_timeout_secs);
    let (inference_port, inference_task) = kask_bridge::LanguageModelInferencePort::new(
        inference_model,
        inference_timeout,
        kask_settings.general.max_concurrency as usize,
        kask_bridge::InferenceResilienceConfig {
            transient_failure_threshold: kask_settings.general.inference_circuit_failure_threshold,
            open_duration: std::time::Duration::from_secs(
                kask_settings.general.inference_circuit_open_secs,
            ),
        },
        async_cx,
    );
    inference_task.detach();

    // Wire the atomic resilience observation source after the model-bearing
    // inference port exists. Rewiring replaces the previous source and resets
    // its receipt cursor, so stale model health cannot produce duplicate
    // deviations. The bridge retains enforcement; Regulation observes circuit
    // transitions and later recovery without depending on Zed types.
    let inference_resilience_source: std::sync::Arc<
        dyn hkask_regulation::InferenceResilienceSource,
    > = std::sync::Arc::new(inference_port.clone());
    let inference_snapshot_source: std::sync::Arc<dyn hkask_regulation::InferenceSnapshotSource> =
        std::sync::Arc::new(inference_port.clone());
    {
        let loop_for_resilience = cybernetics_loop.clone();
        gpui_tokio::Tokio::spawn(cx, async move {
            let mut loop_guard = loop_for_resilience.write().await;
            loop_guard.set_inference_resilience_source(inference_resilience_source);
            loop_guard.set_inference_snapshot_source(inference_snapshot_source);
        })
        .detach();
    }

    let inference_port: std::sync::Arc<dyn hkask_types::InferencePort> =
        std::sync::Arc::new(inference_port);

    // Publish the app-wide port for consumers that wired before the inference
    // stack existed — the memory ingest path reads it lazily per turn for
    // write-time chunk tagging. The mutex global (not a OnceLock) survives the
    // model-resolved re-wire, which replaces the port.
    kask_bridge::set_global_inference_port(inference_port.clone());

    // Start the inference IPC server so MCP server child processes can route
    // inference through zed's LanguageModelRegistry (with zed's configured
    // API keys) instead of constructing their own MediaRouter with separate
    // keys.
    //
    // zed-kask: P7h — swap-first. When the no-op server from the deferred
    // task is holding the socket, replace its serving ports in place: the
    // socket path (and every MCP child's `HKASK_INFERENCE_SOCKET` /
    // `HKASK_INFERENCE_TIMEOUT_SECS`) is unchanged, so the env-diff restart
    // logic in `sync_kask_mcp_runtime_servers` sees no change and no child
    // restarts. The pre-P7h behavior started a SECOND server at a new
    // nonce path, turning the model-resolved re-wire into an env change
    // that killed and respawned the whole first launch wave (measured
    // 2026-10-02: 30 restart events, portfolio 4× in 13 s, ~2.5 min to
    // fleet stability). Fresh-start remains the fallback for the no-server
    // case: the no-op start failed, or the model was already configured at
    // deferred-task time so this call starts the first server.
    let mut ipc_established = false;
    if kask_bridge::swap_inference_ipc_ports(inference_port.clone(), embedding_port.clone()) {
        log::info!(
            "hKask inference IPC ports swapped in place (no-op → real) — socket path \
             unchanged, no MCP child restarts"
        );
        ipc_established = true;
    } else {
        match kask_bridge::InferenceIpcServer::start(inference_port, embedding_port, cx) {
            Ok(ipc_server) => {
                let socket_path = ipc_server.socket_path().to_string_lossy().to_string();
                kask_bridge::set_inference_socket_path(&socket_path);
                log::info!(
                    "hKask inference IPC server started at {socket_path} — \
                     MCP servers will route inference through zed"
                );
                // The server's tasks are detached inside `start` and run for the
                // process lifetime: the tokio listener (detach-on-drop) and the
                // GPUI-side channel tasks (explicit `.detach()` — a GPUI `Task`
                // is CANCELLED on handle drop, so storing the handles here would
                // kill the credential/list_models/worktree channels when this
                // closure's scope ends). Dropping this value is therefore
                // harmless; the binding exists only to acknowledge the result.
                let _ipc_server = ipc_server;
                ipc_established = true;
            }
            Err(e) => {
                log::warn!(
                    "Failed to start inference IPC server: {e} — \
                     MCP servers will fall back to MediaRouter (media-only)"
                );
            }
        }
    }
    if ipc_established {
        // zed-kask: D3/D8 — refresh the single managed path after the
        // inference socket is available. First remove stale per-project
        // descriptors and raw shadow entries, then restart governed
        // McpRuntime children whose environment changed. With the stable
        // socket + in-place port swap (P7h) there is no diff to restart on
        // the re-wire — these syncs are the socketless→socket transition
        // for the fresh-start path and a no-op for the swap path.
        sync_kask_mcp_servers(cx);
        sync_kask_mcp_runtime_servers(mcp_runtime, restart_env, launch_pass_complete, cx);
    }

    // This stack's port is the process-global inference port
    // (`set_global_inference_port`) that the kask inference surface — skill
    // execution and the curator session factory included — reads; there is
    // no second port. The edit-prediction route retired with D24 (2026-10-31).
    InferenceStackWiring::WiredToConfigured
}

/// Arm the startup credential-recovery sweep — the actuator for the
/// wedged-portal class (the 2026-10-04, 2026-10-25 and 2026-10-26
/// incidents; cards 810bf6af / fec4e7c7).
///
/// One canary probe of the OS keychain (the DB-passphrase slot) runs
/// `FIRST_PROBE_DELAY` after startup — past the healthy credential-loading
/// race, so a healthy portal disarms having fired nothing. A transient
/// failure (Timeout/Platform — "temporarily unreachable", which the
/// credentials-provider boundary reports the same as "absent") arms a
/// fast backoff sweep; when a later probe shows the portal answering
/// again, the sweep re-fires `SettingsStore::notify_observers` — the
/// same push the credential-write settings-UI path uses — which
/// re-triggers the provider credential loads (`ApiKeyState` retries from
/// `NotPresent`), the MCP env rebuild (its diff restarts affected
/// children), and the registry events the inference-stack and
/// edit-prediction retry loops wait for. Observed live 2026-10-26: those
/// loads re-fired through *incidental* observer fires and the session
/// recovered; live 2026-10-25 no fire happened and the session stayed
/// degraded until an operator restart — this sweep arms the recovery
/// deterministically.
///
/// The sweep is a lifetime guardian, not a bounded probe: exhausting the
/// fast schedule begins a reduced watch (`LIFETIME_WATCH_DELAY`) that
/// runs for the session's life, logged once at the transition — the
/// 2026-12-06 incident recovered ~3 minutes after the old budget
/// expired, so a resignation warn would have been a lie twice over.
/// Recovery fires the notify and KEEPS the watch: a portal that wedged
/// once has demonstrated it can wedge again.
///
/// Honest-failure contract preserved: no signal is suppressed. Arming
/// logs at info, retries at debug, the watch transition at warn (once);
/// every startup warning stands.
/// The handles the durable regulation archive upgrade needs. Captured once
/// in the deferred wiring task so the first-pass attempt and the recovery
/// retry share one idempotent upgrade path.
#[derive(Clone)]
struct RegulationArchiveWiring {
    username: String,
    mcp_runtime: std::sync::Arc<hkask_mcp::McpRuntime>,
    cybernetics_loop: std::sync::Arc<tokio::sync::RwLock<hkask_regulation::CyberneticsLoop>>,
    regulation_ledger: std::sync::Arc<tokio::sync::RwLock<hkask_regulation::RegulationLedger>>,
    skill_outcome_archive:
        std::sync::Arc<std::sync::OnceLock<kask_bridge::CuratorRegulationArchive>>,
    feedback_runtime: tokio::runtime::Handle,
    registry: kask_bridge::DatabaseRegistry,
    /// The one curator store set, shared with the memory port. The Ok
    /// provisioning branch fills it before the first archive attempt; the
    /// credential-recovery retry fills it when startup had no passphrase.
    curator_store: std::sync::Arc<std::sync::OnceLock<kask_bridge::CuratorStoreHandle>>,
    embedding_dim: usize,
    memory_life_days: f64,
}

/// Upgrade the regulation event sinks to the durable `RegulationArchive` on
/// the curator's curator.db — the same DB the curator MCP server's
/// `reg_query` and `curator_algedonic_log` tools read. Returns true when the
/// archive is wired.
///
/// The first-pass call and the recovery retry share this path. It is invoked
/// only while the archive is unwired; the retry decision core
/// (`RegulationArchiveRecovery`) latches success so a later recovery signal
/// never re-runs a successful upgrade. `set_event_sink` re-arms archive
/// retention, and the recorder setters are process-global `OnceLock`s, so a
/// repeat call keeps the first recorder rather than panicking.
///
/// Residual risk: the recorder depends on the credential plane until its
/// retry lands. If the sweep never observes a transient (the portal answers
/// at its first probe) or the failure is not credential-related (a malformed
/// `curator.db`), no recovery signal fires and the archive stays unwired for
/// the boot; the startup warning names the condition and a restart after
/// repair is the remedy.
async fn upgrade_regulation_archive(
    cx: &mut gpui::AsyncApp,
    wiring: &RegulationArchiveWiring,
    passphrase: String,
) -> bool {
    // Every database open runs on the background executor: this task is on
    // the foreground, where an open freezes the window for as long as it
    // takes.
    // The archive is the regulation half of the same store set the memory
    // port holds. `ensure_open_with_passphrase` is a no-op for a healthy
    // store on the same credential; a credential-recovery retry passes the
    // reprovisioned passphrase and replaces both halves in place. The open
    // and any credential reopen run on the background executor — this task
    // is on the foreground, where a KDF open freezes the window.
    let store_slot = wiring.curator_store.clone();
    let store_registry = wiring.registry.clone();
    let store_passphrase = passphrase.clone();
    let embedding_dim = wiring.embedding_dim;
    let memory_life_days = wiring.memory_life_days;
    let store = cx
        .background_spawn(async move {
            let store = store_slot
                .get_or_init(|| {
                    kask_bridge::CuratorStoreHandle::open(
                        &store_passphrase,
                        embedding_dim,
                        memory_life_days,
                        store_registry,
                    )
                })
                .clone();
            store.ensure_open_with_passphrase(&passphrase);
            store
        })
        .await;
    let Some(archive) = store.regulation_archive() else {
        log::warn!(
            "hKask regulation archive unavailable — regulation spans will be dropped. \
             Remediation: ensure the curator curator.db can be opened (HKASK_CURATOR_DB, DB passphrase)."
        );
        return false;
    };

    let sink: std::sync::Arc<dyn hkask_types::RegulationSink> = archive.clone();
    wiring.mcp_runtime.set_event_sink(sink.clone());
    {
        let mut loop_guard = wiring.cybernetics_loop.write().await;
        loop_guard.set_event_sink(sink);
    }

    // Operator-feedback history is durable in the RegulationArchive and
    // rehydrates the bounded ledger view before new ratings are accepted.
    // The direct feedback tool receives success only after
    // `persist_operator_feedback` commits its row; the live ledger update
    // may follow asynchronously because restart recovery reads the archive.
    {
        let ledger = wiring.regulation_ledger.clone();
        let archive_for_hydration = archive.clone();
        let hydrated = cx
            .background_spawn(async move {
                let ledger = ledger.read().await;
                kask_bridge::hydrate_operator_feedback(&archive_for_hydration, &ledger).await
            })
            .await;
        match hydrated {
            Ok(restored) => tracing::info!(
                target: "reg.storage",
                restored,
                "Hydrated operator-feedback history from RegulationArchive"
            ),
            Err(error) => tracing::warn!(
                target: "reg.storage",
                %error,
                "Failed to hydrate operator-feedback history from RegulationArchive"
            ),
        }
    }

    // zed-kask: D59 — make skill outcomes durable from here on (the single
    // recorder is wired at startup).
    if wiring.skill_outcome_archive.set(archive.clone()).is_err() {
        tracing::warn!(
            target: "reg.storage",
            "skill outcome archive already set; keeping the first"
        );
    }

    // zed-kask: D59 — always-on mechanical skill-use issue capture: tool
    // failures under an active skill are durable
    // `reg.skill.<id>.tool_failure` records.
    {
        let archive_for_failures = archive.clone();
        agent::set_skill_tool_failure_recorder(std::sync::Arc::new(
            move |skill_id, invoker, tool, error| {
                let payload = serde_json::json!({
                    "invoker": invoker,
                    "tool": tool,
                    "error": error,
                });
                if let Err(error) = kask_bridge::persist_skill_tool_failure(
                    &archive_for_failures,
                    skill_id,
                    payload,
                ) {
                    tracing::warn!(
                        target: "reg.storage",
                        skill_id,
                        %error,
                        "Failed to persist skill tool failure; the gemba walk will not see it"
                    );
                }
            },
        ));
    }

    let archive_for_feedback = archive.clone();
    let ledger_for_feedback = wiring.regulation_ledger.clone();
    let feedback_runtime = wiring.feedback_runtime.clone();
    agent::set_operator_feedback_recorder(std::sync::Arc::new(
        move |skill_id, accepted, note, verdict_ref| {
            let payload = hkask_regulation::OperatorFeedbackObservation::model_reported(
                accepted,
                note.map(str::to_string),
                verdict_ref.map(str::to_string),
            )
            .into_payload();
            kask_bridge::persist_operator_feedback(
                &archive_for_feedback,
                skill_id,
                payload.clone(),
            )
            .map_err(|error| {
                format!("failed to persist operator feedback for {skill_id}: {error}")
            })?;

            let skill_id = skill_id.to_string();
            let ledger = ledger_for_feedback.clone();
            feedback_runtime.spawn(async move {
                let ledger = ledger.read().await;
                ledger
                    .record_skill_span(
                        &skill_id,
                        hkask_regulation::SkillPhase::OperatorFeedback,
                        payload,
                    )
                    .await;
            });
            Ok(())
        },
    ));

    // zed-kask: maintenance tick — WAL checkpoint + incremental_vacuum +
    // reg_records retention on a slow cadence. Prevents WAL checkpoint
    // starvation under long-lived readers and unbounded `reg_records`
    // growth (the table has no TTL; without this tick the SQLite file
    // bloats over days/weeks of continuous running, slowing every
    // regulation query).
    let archive_for_maintenance = archive.clone();
    gpui_tokio::Tokio::spawn(cx, async move {
        // 5-minute checkpoint cadence; 24-hour retention cadence.
        let mut checkpoint_interval = tokio::time::interval(std::time::Duration::from_secs(300));
        let mut retention_interval = tokio::time::interval(std::time::Duration::from_secs(86400));
        checkpoint_interval.tick().await; // skip immediate first tick
        retention_interval.tick().await;
        loop {
            tokio::select! {
                _ = checkpoint_interval.tick() => {
                    if let Err(e) = archive_for_maintenance.checkpoint() {
                        tracing::warn!(
                            target: "reg.storage",
                            error = %e,
                            "RegulationArchive maintenance checkpoint failed"
                        );
                    }
                }
                _ = retention_interval.tick() => {
                    // Per-span retention: the reg.tool.completed per-call
                    // telemetry (98% the regulation loop's own 10s sensing
                    // polls, measured 2026-09-30) ages out at 7 days; every
                    // other span keeps the uniform 30-day cutoff below.
                    let telemetry_cutoff =
                        chrono::Utc::now() - chrono::Duration::days(7);
                    if let Err(e) = archive_for_maintenance
                        .delete_older_than_in_span(telemetry_cutoff, "reg.tool.completed")
                    {
                        tracing::warn!(
                            target: "reg.storage",
                            error = %e,
                            "RegulationArchive span retention delete failed"
                        );
                    }
                    // Retain 30 days of regulation records.
                    let cutoff = chrono::Utc::now() - chrono::Duration::days(30);
                    if let Err(e) = archive_for_maintenance.delete_older_than(cutoff) {
                        tracing::warn!(
                            target: "reg.storage",
                            error = %e,
                            "RegulationArchive retention delete failed"
                        );
                    }
                }
            }
        }
    })
    .detach();
    log::info!(
        "hKask regulation archive wired — regulation spans now persist to curator curator.db (maintenance tick: 5m checkpoint, 24h retention)"
    );
    true
}

/// Re-run provision → open → upgrade for the recovery retry. Provisioning
/// is idempotent (env → existing keychain entry → first-run generation).
async fn provision_and_upgrade_regulation_archive(
    cx: &mut gpui::AsyncApp,
    wiring: &RegulationArchiveWiring,
) -> bool {
    let username = wiring.username.clone();
    match cx
        .background_spawn(async move { kask_bridge::provision_agent(&username) })
        .await
    {
        Ok(provisioned) => upgrade_regulation_archive(cx, wiring, provisioned.passphrase).await,
        Err(error) => {
            log::warn!("hKask regulation archive retry: provisioning still failing: {error}");
            false
        }
    }
}

/// Spawn the non-blocking recovery retry for the archive upgrade.
///
/// Keyed on the credential sweep's recovery signal — NOT a raw settings
/// observer — so ordinary settings changes never re-provision. The rest of
/// the deferred block (embedding/memory wiring) never waits on this task.
fn spawn_regulation_archive_retry(
    cx: &mut gpui::AsyncApp,
    wiring: RegulationArchiveWiring,
    recovery_signal: std::sync::Arc<tokio::sync::Notify>,
) {
    use kask_bridge::regulation_archive_recovery::{
        ArchiveRetryDecision, RegulationArchiveRecovery,
    };

    cx.spawn(async move |cx| {
        let mut recovery = RegulationArchiveRecovery::new();
        recovery.note_startup_unwired();
        loop {
            recovery_signal.notified().await;
            match recovery.on_recovery_signal() {
                ArchiveRetryDecision::Idle => {
                    if recovery.is_wired() {
                        break;
                    }
                }
                ArchiveRetryDecision::Retry => {
                    let wired = provision_and_upgrade_regulation_archive(cx, &wiring).await;
                    recovery.complete_attempt(wired);
                    if wired {
                        log::info!(
                            "hKask regulation archive wired after credential recovery — regulation spans now persist to curator curator.db"
                        );
                        break;
                    }
                    log::warn!(
                        "hKask regulation archive still unavailable after credential recovery — awaiting the next recovery signal"
                    );
                }
            }
        }
    })
    .detach();
}

fn arm_startup_credential_recovery(
    cx: &mut gpui::App,
    archive_recovery_signal: std::sync::Arc<tokio::sync::Notify>,
) {
    use kask_bridge::credential_recovery::{
        CredentialRecoverySweep, FIRST_PROBE_DELAY, LIFETIME_WATCH_DELAY, RecoveryAction,
    };

    cx.spawn(async move |cx| {
        let mut sweep = CredentialRecoverySweep::new();
        cx.background_executor().timer(FIRST_PROBE_DELAY).await;
        loop {
            let outcome = kask_bridge::credential_recovery::probe_canary_outcome().await;
            let was_awaiting = sweep.awaiting_recovery();
            let was_watching = sweep.is_watching();
            match sweep.observe(outcome) {
                RecoveryAction::Disarm => return,
                RecoveryAction::FireNotify => {
                    log::info!(
                        "hKask credential recovery: the secret portal is answering again — \
                         re-firing credential loads so providers and MCP env re-read the \
                         keychain; the reduced watch continues"
                    );
                    // This fork's AsyncApp::update returns the value
                    // directly (no AppDropped Result) — the same idiom the
                    // deferred task's own cx.update bindings use.
                    cx.update(|cx| settings::SettingsStore::notify_observers(cx));
                    // The archive upgrade's recovery retry keys on this
                    // dedicated signal — deliberately not a settings
                    // observer, so ordinary settings changes never
                    // re-provision the agent or re-open the archive.
                    archive_recovery_signal.notify_one();
                    // Recovery is not an exit: a portal that wedged once
                    // can wedge again — the sweep keeps the reduced watch
                    // for the session's life.
                    cx.background_executor().timer(LIFETIME_WATCH_DELAY).await;
                }
                RecoveryAction::ProbeAgain(delay) => {
                    // The one-time transition into the reduced watch
                    // replaces the old resignation warn: the sweep has not
                    // given up — it slowed down.
                    if !was_watching && sweep.is_watching() {
                        log::warn!(
                            "hKask credential recovery: the bounded fast sweep is exhausted — \
                             continuing a reduced {LIFETIME_WATCH_DELAY:?} watch for the \
                             session's life. Credential reads that failed at startup stay \
                             failed until the portal answers or the session restarts; \
                             credentials can be set via their env vars to bypass the \
                             keychain; the per-credential warnings above name each \
                             affected key"
                        );
                    } else if was_awaiting {
                        log::debug!(
                            "hKask credential recovery: portal still wedged — next probe \
                             in {delay:?}"
                        );
                    } else {
                        log::info!(
                            "hKask credential recovery sweep armed — the startup keychain \
                             probe failed transiently; probing for portal recovery, next \
                             probe in {delay:?}"
                        );
                    }
                    cx.background_executor().timer(delay).await;
                }
            }
        }
    })
    .detach();
}

/// Reconcile the app-level `ContextServerDescriptorRegistry` with the
/// current kask MCP settings.
///
// zed-kask: D3 — reject stale per-project registrations.
/// Unregisters kask descriptors and removes raw settings entries that could
/// spawn duplicate, keyless children through `ContextServerStore`. The
/// governed `McpRuntime` alone starts and restarts kask server processes.
/// Called at startup, on settings changes, and after inference IPC startup.
fn sync_kask_mcp_servers(cx: &mut gpui::App) {
    // zed-kask: diagnostic for the settings-reactivity defect (2026-08-29):
    // live probes showed this function's effects on settings CHANGES never
    // happen (no shadowing removal, no override re-sync) while the startup
    // direct calls demonstrably run. This line makes every invocation
    // observable in Zed-Kask.log — paired with the watcher-reload line in
    // settings_store.rs, one settings change pins whether the observer fires.
    log::info!("Kask MCP sync fired (startup call or settings change)");
    // zed-kask: single spawn authority (I1, 2026-08-29). Kask built-in
    // servers are NOT registered with zed's per-project ContextServerStore:
    // that path spawned per-project instances whose env came from settings
    // entries — the keyless-server defect. The governed McpRuntime owns
    // every kask server process; the agent's tools surface via
    // `agent::set_kask_tool_source`. This function now only (a) defensively
    // unregisters any descriptor squatting a kask built-in ID — the
    // extension proxy (context_server_store/extension.rs), the one
    // non-test register site besides kask itself, registers descriptors
    // under extension-supplied, unnamespaced IDs in this process-global
    // registry, so a kask ID can be occupied from outside (an "older
    // build" cannot reach an in-process registry; the former rationale
    // was impossible) — and (b) removes raw `context_servers` entries for
    // kask IDs — the namespace guard: a raw entry would still spawn a
    // keyless instance through the generic store path.
    let registry =
        project::context_server_store::registry::ContextServerDescriptorRegistry::default_global(
            cx,
        );
    registry.update(cx, |registry, cx| {
        for server in kask_bridge::BUILT_IN_MCP_SERVERS {
            if registry.context_server_descriptor(server.id).is_some() {
                registry.unregister_context_server_descriptor_by_id(server.id, cx);
                log::info!(
                    "Unregistered a descriptor squatting kask MCP server ID '{}' from zed context servers",
                    server.id
                );
                cx.notify();
            }
        }
    });

    // zed-kask: raw `context_servers` entries for built-in kask IDs can
    // independently spawn keyless per-project children through the generic
    // store path. Remove them so the governed runtime remains the only
    // spawn authority, summarized in
    // one warn (count + IDs) so the operator sees the correction without a
    // wall of near-identical lines. The write is self-
    // terminating: the next observer pass finds nothing to remove, and
    // D32's no-op-write skip covers the boundary. Removal logic pinned by
    // `remove_shadowing_context_server_entries_*` tests in kask_bridge.
    let shadowed: Vec<std::sync::Arc<str>> = cx
        .global::<SettingsStore>()
        .raw_user_settings()
        .map(|user| kask_bridge::shadowed_context_server_entry_ids(&user.content))
        .unwrap_or_default();
    if !shadowed.is_empty() {
        // zed-kask: one summary warn, not one per entry — a dozen kask
        // servers made every startup emit a wall of near-identical lines,
        // burying which IDs were corrected in repetition.
        let ids = shadowed
            .iter()
            .map(|id| id.as_ref())
            .collect::<Vec<_>>()
            .join(", ");
        log::warn!(
            "Removing {count} raw context_servers {noun} ({ids}) — each shadows the \
             kask-managed registration and silently drops its credentials/inference env. \
             Configure kask servers via the kask.mcp settings (or \
             HKASK_MCP_<SERVER_ID>_BIN — uppercase, dashes as underscores — for a \
             custom binary).",
            count = shadowed.len(),
            noun = if shadowed.len() == 1 {
                "entry"
            } else {
                "entries"
            },
            ids = ids,
        );
        settings::update_settings_file(<dyn Fs>::global(cx), cx, |content, _| {
            kask_bridge::remove_shadowing_context_server_entries(content);
        });
    }
}

/// Build the env map for a kask MCP server child process via the single
/// canonical path (`build_mcp_server_env`).
///
/// Extracted so the deferred launch loop and the settings-change restart
/// observer construct env identically — a divergence would restart servers
/// with different env than the launch, or miss that the env changed. The
/// per-project `ContextServerStore` path no longer composes env at all
/// (single spawn authority, 2026-08-29) — the governed `McpRuntime` is the
/// only spawn path and the only env consumer.
/// The agent's kask tool source: the governed `McpRuntime` behind a
/// synchronous cache. `tools()` is sync (the agent registry reads it on the
/// foreground); a background tokio task refreshes the cache from the
/// runtime's registered surface. Dispatch goes through the runtime's
/// governed `invoke` — metered, self-healing, circuit-broken.
struct ZedKaskToolSource {
    runtime: std::sync::Arc<hkask_mcp::McpRuntime>,
    cache: std::sync::Arc<std::sync::RwLock<Vec<agent::KaskToolDescriptor>>>,
}

impl agent::KaskToolSource for ZedKaskToolSource {
    fn tools(&self) -> Vec<agent::KaskToolDescriptor> {
        self.cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn running_server_ids_now(&self) -> Option<Vec<String>> {
        self.runtime.try_running_server_ids()
    }

    fn invoke(
        &self,
        server_id: &str,
        caller: Option<hkask_types::WebID>,
        agent_id: Option<project::AgentId>,
        tool: &str,
        args: serde_json::Value,
        provenance: hkask_types::InferenceProvenance,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<serde_json::Value, String>> + Send>,
    > {
        let runtime = self.runtime.clone();
        let server_id = server_id.to_string();
        let tool = tool.to_string();
        let agent_identity = agent_id.map(|id| id.to_string());
        Box::pin(async move {
            // zed-kask: D-seam — F6/P2. Attribute metering/regulation spans
            // to the actual calling thread when the host supplied one;
            // fall back to the pre-existing shared constant only when it
            // did not (non-thread-tied dispatch — tests, or a future
            // caller that has no `Thread` to derive from). This is a
            // metering/attribution identity, not a capability grant.
            let caller_webid =
                caller.unwrap_or_else(|| hkask_types::WebID::for_agent_name("zed-agent"));
            // zed-kask: D100 (M5 write side) — the calling thread's D100
            // mark rides the envelope's parent-set `_meta` to the servers'
            // per-call read side; the plain `McpRuntime::invoke` entry (every
            // non-thread-routed caller) stays un-stamped.
            runtime
                .invoke_with_call_provenance(
                    &server_id,
                    &tool,
                    args,
                    caller_webid,
                    agent_identity,
                    provenance,
                )
                .await
                .map_err(|error| error.to_string())
        })
    }
}

async fn kask_server_env(
    server_id: &str,
    sweep: &kask_bridge::CredentialSweep,
    cx: &mut gpui::AsyncApp,
) -> hkask_types::ServerEnv {
    let settings = cx.update(|cx| kask_bridge::KaskSettings::get_global(cx).clone());
    let credentials_provider = cx.update(|cx| zed_credentials_provider::global(cx));
    let ardia_data_dir = (server_id == "ardia").then(ardia_browser::embedded_data_dir);
    kask_bridge::build_mcp_server_env_with_sweep(
        server_id,
        &settings,
        credentials_provider.as_ref(),
        kask_bridge::get_inference_socket_path().as_deref(),
        kask_bridge::get_inference_timeout_secs(),
        ardia_data_dir.as_deref(),
        sweep,
        cx,
    )
    .await
}

/// The env keys whose presence or value differs between two server env maps.
///
/// Keys only — several values are credentials and must not reach the log.
fn changed_env_keys(
    previous: &hkask_types::ServerEnv,
    current: &hkask_types::ServerEnv,
) -> Vec<String> {
    let mut keys: Vec<String> = previous
        .iter()
        .filter(|(key, value)| current.get(key) != Some(value.as_str()))
        .map(|(key, _)| key.clone())
        .chain(
            current
                .iter()
                .map(|(key, _)| key.clone())
                .filter(|key| previous.get(key).is_none()),
        )
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

// zed-kask: D51 — process exit skips destructors, so explicitly stop the
// session's MCP runtime while the tokio reactor is still available.
fn wire_kask_mcp_shutdown(runtime: std::sync::Arc<hkask_mcp::McpRuntime>, cx: &mut gpui::App) {
    let handle = gpui_tokio::Tokio::handle(cx);
    let background = cx.background_executor().clone();
    cx.on_app_quit(move |_| {
        let runtime = runtime.clone();
        let handle = handle.clone();
        let background = background.clone();
        async move {
            // GPUI quit cannot be cancelled from this observer. Do not turn
            // incomplete cleanup into successful observer completion: retry
            // until the registered owners finish so embedded teardown cannot
            // overtake them. Await each attempt and the backoff so pending
            // quit yields to the foreground instead of starving other
            // observers. The GPUI timer also avoids constructing a Tokio timer
            // outside runtime context on the error path. Persistent failure stays visible and requires
            // operator intervention rather than a silent process leak.
            loop {
                let shutdown = {
                    let runtime = runtime.clone();
                    handle.spawn(async move { runtime.shutdown_all().await })
                };
                match shutdown.await {
                    Ok(Ok(())) => {
                        log::info!("hKask MCP runtime shut down for session exit");
                        break;
                    }
                    Ok(Err(error)) => {
                        log::error!(
                            "hKask MCP runtime cleanup is incomplete; quit remains pending retry: {error}"
                        );
                    }
                    Err(error) => {
                        log::error!(
                            "hKask MCP runtime shutdown task failed; quit remains pending retry: {error}"
                        );
                    }
                }
                background
                    .timer(std::time::Duration::from_secs(1))
                    .await;
            }
        }
    })
    .detach();
}

// zed-kask: D3/D8 — F25: sync_kask_mcp_runtime_servers (governed McpRuntime restart).
/// Re-sync the governed `McpRuntime` server processes when kask settings
/// change (e.g. model settings, credit ceilings, provider toggles).
///
/// `sync_kask_mcp_servers` (above) only removes stale per-project entries.
/// The governed McpRuntime instances — which the
/// kask panel's `ToolInvoker` and the skill execution route through — are
/// started once at login and would otherwise keep their startup env forever
/// (a model-settings change would never re-route the panel's own tool
/// calls). This restarts exactly the servers whose computed env actually
/// changed; servers not yet tracked by the deferred launch (empty baseline)
/// are left alone. The baseline is recorded by the launch loop, so this
/// observer is a no-op until the governed servers are actually running.
///
/// zed-kask: D45 — load/unload support. The env diff alone cannot see a
/// `kask.mcp` load toggle: `kask_server_env` does not include the override,
/// so a server toggled OFF keeps its old env (the diff sees no change and the
/// server keeps running), and a server toggled ON that was never launched has
/// no baseline to diff against (nothing starts it). This observer therefore
/// also computes the load set — the same expression the deferred launch loop
/// uses — and stops/starts explicitly through the runtime's own primitives,
/// so the existing self-healing semantics apply: `stop_server` drops the
/// launch spec (a deliberately unloaded server is not resurrected by the
/// health supervisor or the on-demand reconnect), and `start_server_with_env`
/// carries the startup retry/backoff, launch-spec recording, and health
/// supervisor wiring. The start path is gated on the launch-pass-complete
/// latch (set at the end of the deferred launch loop): before it, "no
/// baseline" means the launch pass has not decided yet, and an observer-side
/// start could race the launch loop with an env computed before the
/// inference socket exists (the socketless-server defect class). The latch
/// also makes the launch loop's "on start failure the baseline is dropped so
/// a later settings change retries" contract real: a failed start leaves no
/// baseline, and the next observer pass retries it.
fn sync_kask_mcp_runtime_servers(
    mcp_runtime: std::sync::Arc<hkask_mcp::McpRuntime>,
    last_env: std::sync::Arc<
        std::sync::Mutex<std::collections::HashMap<String, hkask_types::ServerEnv>>,
    >,
    launch_pass_complete: std::sync::Arc<std::sync::atomic::AtomicBool>,
    cx: &mut gpui::App,
) {
    let server_ids: Vec<&'static str> = kask_bridge::builtin_mcp_server_ids();
    // The load set, resolved from the same settings source and effective
    // policy the deferred launch loop reads (`KaskSettings::get_global`).
    let kask_settings = kask_bridge::KaskSettings::get_global(cx);
    agent_skills::set_global_skills_dir_override(Some(
        kask_settings
            .resolved_data_dir()
            .join(hkask_types::agent_paths::SKILLS_DIR),
    ));
    agent::set_kask_artifacts_dir_override(Some(kask_settings.resolved_artifacts_dir()));
    let kask_mcp = kask_settings.mcp.clone();
    let load_states: Vec<(&'static str, bool)> = server_ids
        .iter()
        .map(|server_id| (*server_id, kask_mcp.server_loaded(server_id)))
        .collect();
    cx.spawn(async move |cx| {
        // Build the changed-server list on the foreground — `kask_server_env`
        // needs `AsyncApp` (not `Send`). Do NOT hold a tokio `enter()` guard
        // across these `.await`s: when this observer fires twice (e.g. a mode
        // toggle plus a window-close registry churn), two `cx.spawn` tasks each
        // acquired a guard and interleaved at await points, panicking with
        // "EnterGuard values dropped out of order" (tokio runtime/context/
        // current.rs). The tokio-dependent stop/start is dispatched into
        // `Tokio::spawn` below, which enters the reactor on the worker thread
        // — no foreground guard held across awaits (the `.rules` "background_
        // spawn of tokio-dependent futures" pattern).
        let mut to_stop: Vec<&'static str> = Vec::new();
        let mut to_start: Vec<(
            &'static str,
            &'static kask_bridge::BuiltinMcpServer,
            hkask_types::ServerEnv,
        )> = Vec::new();
        let mut to_restart: Vec<(
            &'static str,
            &'static kask_bridge::BuiltinMcpServer,
            hkask_types::ServerEnv,
            hkask_types::ServerEnv,
        )> = Vec::new();
        // zed-kask: hang-audit Pr3 — one sweep per restart pass, so a
        // credential shared across servers costs one keychain read here;
        // the NEXT observer pass re-reads fresh (the nudge contract).
        let credential_sweep = kask_bridge::CredentialSweep::new();
        for (server_id, loaded) in load_states {
            let server = kask_bridge::BUILT_IN_MCP_SERVERS
                .iter()
                .find(|server| server.id == server_id)
                .expect("load states come from the canonical catalog");
            let env = kask_server_env(server_id, &credential_sweep, cx).await;
            let previous = last_env
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(server_id)
                .cloned();
            match previous {
                Some(previous) => {
                    if !loaded {
                        // Unload: the server was launched (baseline exists) and
                        // the settings no longer load it. The detailed stop is
                        // idempotent and drops the launch spec, so neither the
                        // health supervisor nor the on-demand reconnect
                        // resurrects it. Its result determines whether the
                        // baseline must remain for a later settings-pass retry.
                        to_stop.push(server_id);
                    } else if previous != env {
                        // Name the keys that changed. A restart tears down live
                        // connections and fails every in-flight panel call, so
                        // "env changed" alone is not enough to tell a deliberate
                        // settings toggle from an ordering artifact (e.g. a
                        // credential that only resolved after launch). Values are
                        // never logged — several are credentials.
                        log::info!(
                            "Kask MCP server '{server_id}' env changed — restarting (McpRuntime); \
                             changed keys: {}",
                            changed_env_keys(&previous, &env).join(", ")
                        );
                        // zed-kask: P7h — record the new baseline AT RESTART
                        // INITIATION, on the same synchronous stretch as the
                        // diff decision, so a sync that fires while the async
                        // stop/start is still in flight sees the new env as
                        // the baseline and restarts nothing. Recording only
                        // after the async start completed let the 2026-10-02
                        // startup's overlapping syncs (socket-set re-sync +
                        // settings observer + wiring re-sync) each re-restart
                        // the same server — portfolio 4× in 13 s. The deferred
                        // launch loop already records before starting; this
                        // is the same discipline.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(server_id.to_string(), env.clone());
                        to_restart.push((server_id, server, previous, env));
                    }
                }
                None => {
                    // No baseline: either the deferred launch pass has not run
                    // for this server yet (do NOT start it here — the launch
                    // pass owns startup ordering, and an env computed before
                    // the inference socket exists would ship a socketless
                    // server), or the server was unloaded / failed to start
                    // and its baseline was removed. The launch-pass-complete
                    // latch distinguishes them: once the pass has run, a loaded
                    // server with no baseline is a genuine load transition or
                    // a retry of a failed start.
                    if loaded && launch_pass_complete.load(std::sync::atomic::Ordering::SeqCst) {
                        // zed-kask: P7h — record at initiation (the same
                        // discipline as the restart arm and the deferred
                        // launch loop); removed again on start failure so the
                        // next pass retries.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(server_id.to_string(), env.clone());
                        to_start.push((server_id, server, env));
                    }
                }
            }
        }
        if to_stop.is_empty() && to_start.is_empty() && to_restart.is_empty() {
            return;
        }
        // `stop_server` / `start_server_with_env` drive tokio primitives
        // (process, rmcp). `McpRuntime: Send + Sync` (its `governance` field is
        // `Option<ToolGovernance>`, all-Send-Sync; `RegulationSink: Send +
        // Sync`), so this future is `Send` and `Tokio::spawn` accepts it.
        let runtime = mcp_runtime.clone();
        let last_env = last_env.clone();
        gpui_tokio::Tokio::spawn(cx, async move {
            for server_id in to_stop {
                kask_bridge::revoke_delegation_grant(server_id);
                match runtime.stop_server_detailed(server_id).await {
                    Ok(_) => {
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(server_id);
                        log::info!(
                            "Kask MCP server '{server_id}' unloaded by settings — stopped (McpRuntime)"
                        );
                    }
                    Err(error) => {
                        if error.entry_removed {
                            last_env
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(server_id);
                            log::warn!(
                                "Kask MCP server '{server_id}' was removed by settings, but process cleanup failed after entry removal: {error}"
                            );
                        } else {
                            // Keep the unload baseline: without it, the next
                            // disabled-server pass would see no launched server
                            // and skip the stop instead of retrying cleanup.
                            log::warn!(
                                "Kask MCP server '{server_id}' unloaded by settings, but process cleanup failed before entry removal: {error}; the next settings pass will retry"
                            );
                        }
                    }
                }
            }
            for (server_id, server, env) in to_start {
                // Discovery publishes metadata. Starting an already-live server
                // is a no-op; concurrent starts converge on one connection.

                match runtime
                    .start_server_with_env_and_args(
                        server_id,
                        server.binary,
                        server.args,
                        env.clone(),
                    )
                    .await
                {
                    Ok(()) => {
                        // The baseline was recorded at initiation (the decision
                        // loop); nothing to record here.
                        log::info!(
                            "Kask MCP server '{server_id}' loaded by settings — started \
                             (McpRuntime)"
                        );
                    }
                    Err(e) => {
                        // Drop the initiation-recorded baseline so the next
                        // observer pass retries through the start path (no
                        // baseline + loaded + latch). The failed start still
                        // recorded a launch spec, so a tool call also
                        // reconnects on demand.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(server_id);
                        let binary_hint = if e.warrants_binary_path_hint() {
                            format!(
                                " — set HKASK_MCP_{}_BIN to the binary path",
                                server_id.to_uppercase()
                            )
                        } else {
                            String::new()
                        };
                        log::warn!(
                            "Kask MCP server '{server_id}' failed to start: {e}{binary_hint}"
                        );
                    }
                }
            }
            for (server_id, server, previous, env) in to_restart {
                if let Err(error) = runtime.stop_server_detailed(server_id).await {
                    if error.entry_removed {
                        // Confirmed removal: the next pass starts fresh, and
                        // start_server rejects any still-pending old owner.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(server_id);
                    } else {
                        // Pre-removal failure: restore the old baseline so the
                        // next pass retries the stop instead of accepting the
                        // old live configuration as the new one.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(server_id.to_string(), previous);
                    }
                    log::warn!(
                        "Kask MCP server '{server_id}' was not restarted because process cleanup failed: {error}; the next settings pass will retry"
                    );
                    continue;
                }
                match runtime
                    .start_server_with_env_and_args(
                        server_id,
                        server.binary,
                        server.args,
                        env.clone(),
                    )
                    .await
                {
                    Ok(()) => {
                        // The baseline was recorded at initiation (the decision
                        // loop) — the insert-vs-expect concern is moot there
                        // because the decision loop writes the entry it just
                        // read, on the same synchronous stretch.
                    }
                    Err(e) => {
                        // Drop the initiation-recorded baseline so the next
                        // observer pass retries through the start path (no
                        // baseline + loaded + latch → to_start). The
                        // initiation record already prevented duplicate
                        // restarts while this attempt was in flight; keeping
                        // it after a failure would suppress the retry.
                        //
                        // `stop_server` already dropped the connection, so the
                        // runtime has no live server for `server_id` right now.
                        // `McpRuntime::call_tool_inner` reconnects on demand from
                        // the recorded launch spec, so panel calls recover without
                        // another settings change — but the failure is still an
                        // operator-visible warning, since a broken binary will not
                        // heal on its own.
                        last_env
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(server_id);
                        log::warn!(
                            "Kask MCP server '{server_id}' restart failed: {e} — the runtime \
                             will retry the connection on the next tool call"
                        );
                    }
                }
            }
        })
        .detach();
    })
    .detach();
}

// ── Kask panel tool-invoker adapter ───────────────────────────────────────
//
// This adapter implements the kask panels' `ToolInvoker` trait (from the
// `hkask-tool-invoker` leaf crate) by delegating to `McpRuntime`'s governed
// dispatch path. It is defined here, in the zed binary crate, because the
// composition root is the natural place for adapter construction.

/// Adapter implementing `hkask_tool_invoker::ToolInvoker` via the `McpRuntime`.
///
/// The dispatch future MUST run on the Tokio runtime, not on the GPUI
/// background executor. `McpRuntime::invoke` → `call_tool_inner` →
/// `try_reconnect` → `start_server_with_env` spawns a child process via
/// `TokioChildProcess`, which requires a Tokio reactor context. The GPUI
/// background executor has no reactor, so a transport-loss-triggered
/// reconnect from a panel tool call would panic with "there is no reactor
/// running" (the `.rules` "background_spawn of tokio-dependent futures"
/// trap). The initial server start avoids this by going through
/// `gpui_tokio::Tokio::spawn`; this adapter must do the same for the
/// on-demand reconnect path. The `McpRuntime::invoke` future is `Send`, so
/// `handle.spawn` is sound. The `JoinHandle` is bridged back to a GPUI `Task`
/// via the background executor (the same pattern `gpui_tokio::Tokio::spawn` uses
/// internally).
struct PanelToolInvoker {
    mcp_runtime: std::sync::Arc<hkask_mcp::McpRuntime>,
    executor: gpui::BackgroundExecutor,
    tokio_handle: tokio::runtime::Handle,
}

// zed-kask: D23 — WorktreeSpawner impl for InferenceIpcServer.
/// Creates a worktree-backed agent thread via `AgentPanelSiblingHost::create_sibling_thread`.
/// Holds a `WeakEntity<AgentPanel>` + `AnyWindowHandle` (both `Send + Sync`) so it can
/// be `Arc`-cloned into the GPUI-side task. The `spawn` method runs inside the
/// GPUI task (which has `&mut AsyncApp`) and calls `create_sibling_thread` with
/// `use_new_worktree: true`.
struct AgentPanelWorktreeSpawner {
    panel: gpui::WeakEntity<AgentPanel>,
    window: gpui::AnyWindowHandle,
}

impl kask_bridge::WorktreeSpawner for AgentPanelWorktreeSpawner {
    fn spawn(
        &self,
        prompt: String,
        title: String,
        worktree_name: Option<String>,
        base_ref: Option<String>,
        allowed_tools: Vec<String>,
        cx: &mut gpui::AsyncApp,
    ) -> gpui::Task<Result<hkask_ipc_wire::inference_ipc::WorktreeThreadInfo, String>> {
        use agent::SiblingThreadHost;
        let panel = self.panel.clone();
        let window = self.window;
        cx.spawn(async move |cx| {
            let panel = panel
                .upgrade()
                .ok_or_else(|| "agent panel no longer available".to_string())?;
            let host = agent_ui::AgentPanelSiblingHost::new(panel.downgrade(), window);
            let request = agent::SiblingThreadRequest {
                title: title.into(),
                prompt,
                delegation_authority: Some(agent::DelegationAuthority::from_mcp_tools(
                    &allowed_tools,
                )),
                agent_id: None,
                model: None,
                use_new_worktree: true,
                worktree_name,
                base_ref,
                // D100/S111-F04 — host-derived; this spawner holds no parent
                // thread to derive the mark from, so it stays unmarked here.
                private_inference_marked: false,
            };
            let info = host
                .create_sibling_thread(request, cx)
                .await
                .map_err(|e| e.to_string())?;
            Ok(hkask_ipc_wire::inference_ipc::WorktreeThreadInfo {
                message: format!(
                    "Worktree thread queued: {} ({}); native session establishment and auto-submit pending",
                    info.title, info.agent_id
                ),
            })
        })
    }
}

impl hkask_tool_invoker::ToolInvoker for PanelToolInvoker {
    fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> gpui::Task<Result<String, hkask_tool_invoker::InvokeError>> {
        use hkask_tool_invoker::InvokeError;
        use hkask_types::WebID;

        // Accounting identity for the call meter — not a credential.
        let webid = WebID::from_persona(hkask_types::event::KASK_PANEL_PERSONA.as_bytes());

        let mcp_runtime = self.mcp_runtime.clone();
        let server = server.to_string();
        let tool = tool.to_string();
        let tokio_handle = self.tokio_handle.clone();

        // Spawn on the Tokio runtime so `try_reconnect` → `start_server_with_env`
        // → `TokioChildProcess::spawn` finds a reactor. See the struct doc for
        // why this cannot be `self.executor.spawn`.
        let join_handle = tokio_handle.spawn(async move {
            // Preserve the retry-safety classification across the seam. A blanket
            // `e.to_string()` erased it and forced panels to treat a restarting
            // MCP server as a permanent failure. `Interrupted` is kept separate
            // from both: its outcome is unknown, so a panel must re-read state
            // rather than retry (which could duplicate a side effect).
            let result = mcp_runtime
                .invoke(&server, &tool, args, webid)
                .await
                .map_err(|error| {
                    let message = error.to_string();
                    match error {
                        hkask_mcp::ToolPortError::Unavailable(_) => {
                            InvokeError::Unavailable(message)
                        }
                        hkask_mcp::ToolPortError::Interrupted(_) => {
                            InvokeError::Interrupted(message)
                        }
                        // The tool's typed kind crosses the seam (SP-03):
                        // panels classify structurally, never by message
                        // text. Pre-dispatch refusals carry no tool kind.
                        hkask_mcp::ToolPortError::EnergyBudgetExceeded(_)
                        | hkask_mcp::ToolPortError::NotFound(_) => InvokeError::Failed {
                            message,
                            kind: None,
                        },
                        hkask_mcp::ToolPortError::InvocationFailed { kind, .. } => {
                            InvokeError::Failed { message, kind }
                        }
                    }
                })?;
            Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| result.to_string()))
        });
        // Bridge the Tokio `JoinHandle` to a GPUI `Task` so the panel can
        // `.await` it on the GPUI side. Cancelling the GPUI task aborts the
        // underlying Tokio task (mirrors `gpui_tokio::Tokio::spawn`).
        let abort_handle = join_handle.abort_handle();
        let cancel = gpui_util::defer(move || {
            abort_handle.abort();
        });
        self.executor.spawn(async move {
            let result = join_handle.await;
            drop(cancel);
            result.map_err(|join_error| {
                use hkask_tool_invoker::InvokeError;
                if join_error.is_cancelled() {
                    InvokeError::Interrupted("panel tool call cancelled".to_string())
                } else {
                    // `is_panic()` is true for panics; `tokio::task::JoinError`
                    // stringifies to the panic message in that case.
                    InvokeError::Failed {
                        message: format!("tokio task failed: {join_error}"),
                        kind: None,
                    }
                }
            })?
        })
    }
}

/// Adapter implementing `hkask_regulation::AlertSink` by forwarding critical
/// regulation alerts to a GPUI foreground task that dispatches them as toasts.
///
/// The metacognition loop calls `on_alert` from a background tokio task when a
/// critical threshold is breached (well exhaustion, variety deficit, low
/// effectiveness). `AsyncApp` is not `Send` (GPUI is single-threaded), so the
/// sink holds a `tokio::sync::mpsc::UnboundedSender` (which is `Send + Sync`)
/// and a GPUI foreground task drains the receiver and dispatches toasts. This
/// closes the algedonic escalation path from S1 (sensor) to S5 (user-facing
/// policy) so the user is notified even when the Kask panel is closed.
///
/// Toast delivery is best-effort: if no window is open (headless, startup),
/// the toast is silently dropped and the alert remains in the logs + ledger.
struct ToastAlertSink {
    tx: tokio::sync::mpsc::UnboundedSender<hkask_regulation::AlertEvent>,
}

impl ToastAlertSink {
    fn new(tx: tokio::sync::mpsc::UnboundedSender<hkask_regulation::AlertEvent>) -> Self {
        Self { tx }
    }
}

impl hkask_regulation::AlertSink for ToastAlertSink {
    fn on_alert(&self, event: &hkask_regulation::AlertEvent) {
        // Only critical alerts warrant a toast. Warning/info alerts stay on
        // their owning surfaces (logs, the review board, and aggregate
        // counts in `curator_status`); this sink does not forward them.
        if !event.critical {
            return;
        }
        // `try_send` is non-blocking; if the channel is full or the receiver
        // was dropped (app shutting down), the alert is logged and swallowed —
        // alert delivery is best-effort, never a correctness path.
        if let Err(e) = self.tx.send(event.clone()) {
            log::warn!(
                "hKask critical alert dropped (toast channel closed/full): {e} — alert: {}",
                event.message
            );
        }
    }
}

const STARTUP_RESTORE_WAIT: Duration = Duration::from_secs(5);

pub(crate) fn open_startup_request(
    request: OpenRequest,
    app_state: Arc<AppState>,
    restore_wait: impl Future<Output = ()> + 'static,
    cx: &mut App,
) -> Task<()> {
    let is_cli_connection = matches!(request.kind, Some(OpenRequestKind::CliConnection(_)));
    if !is_cli_connection && RequestedPaths::of_request(&request).is_none() {
        handle_open_request(request, app_state, cx);
        return Task::ready(());
    }

    cx.spawn(async move |cx| {
        let restore_wait = restore_wait.fuse();
        futures::pin_mut!(restore_wait);
        let Some(mut request) =
            StartupRequest::read(request, &mut restore_wait, &app_state, cx).await
        else {
            return;
        };
        let Some(requested) = cx.update(|cx| request.requested_paths(cx)) else {
            request.open(app_state, cx);
            return;
        };

        let mut requested = cx
            .spawn({
                let fs = app_state.fs.clone();
                let db = cx.update(|cx| workspace::WorkspaceDb::global(cx));
                async move |_| RequestedProject::new(fs.as_ref(), &db, &requested).await
            })
            .fuse();
        let requested = futures::select_biased! {
            requested = requested => Some(requested),
            () = restore_wait => None,
        };
        let Some(requested) = requested else {
            request.open(app_state, cx);
            return;
        };
        let joins_restored_windows = requested.joins_restored_windows;
        let restored_in_time =
            restore_local_windows(&app_state, requested, &mut restore_wait, cx).await;
        if !joins_restored_windows || !restored_in_time {
            request.open_in_new_window();
        }
        request.open(app_state, cx);
    })
}

enum StartupRequest {
    Cli {
        request: cli::CliRequest,
        requests: mpsc::UnboundedReceiver<cli::CliRequest>,
        responses: Box<dyn cli::CliResponseSink>,
    },
    Other(OpenRequest),
}

impl StartupRequest {
    async fn read(
        request: OpenRequest,
        mut restore_wait: &mut (impl FusedFuture<Output = ()> + Unpin),
        app_state: &Arc<AppState>,
        cx: &mut AsyncApp,
    ) -> Option<Self> {
        match request.kind {
            Some(OpenRequestKind::CliConnection((mut requests, responses))) => {
                let request = futures::select_biased! {
                    request = requests.next() => Some(request),
                    () = restore_wait => None,
                };
                let Some(request) = request else {
                    cx.spawn({
                        let app_state = app_state.clone();
                        async move |cx| {
                            handle_cli_connection((requests, responses), app_state, cx).await
                        }
                    })
                    .detach();
                    return None;
                };
                Some(Self::Cli {
                    request: request?,
                    requests,
                    responses,
                })
            }
            _ => Some(Self::Other(request)),
        }
    }

    fn requested_paths(&self, cx: &App) -> Option<RequestedPaths> {
        match self {
            Self::Cli { request, .. } => RequestedPaths::of_cli_request(request, cx),
            Self::Other(request) => RequestedPaths::of_request(request),
        }
    }

    fn open_in_new_window(&mut self) {
        match self {
            Self::Cli {
                request: cli::CliRequest::Open { open_behavior, .. },
                ..
            } => *open_behavior = cli::OpenBehavior::AlwaysNew,
            Self::Cli { .. } => {}
            Self::Other(request) => request.open_behavior = Some(cli::OpenBehavior::AlwaysNew),
        }
    }

    fn open(self, app_state: Arc<AppState>, cx: &mut AsyncApp) {
        match self {
            Self::Cli {
                request,
                requests,
                responses,
            } => cx
                .spawn(async move |cx| {
                    handle_cli_request(request, requests, responses, app_state, cx).await
                })
                .detach(),
            Self::Other(request) => cx.update(|cx| handle_open_request(request, app_state, cx)),
        }
    }
}

struct KaskCriticalAlertToast;

/// Spawn a GPUI foreground task that drains the alert receiver and dispatches
/// a toast for each critical alert. Returns when the sender is dropped (app
/// shutdown). Must be called from the GPUI foreground thread.
fn spawn_alert_toast_drainer(
    mut rx: tokio::sync::mpsc::UnboundedReceiver<hkask_regulation::AlertEvent>,
    cx: &mut gpui::App,
) {
    cx.spawn(async move |cx| {
        while let Some(event) = rx.recv().await {
            // Only critical alerts reach this point (the sink filters), but
            // double-check in case the sender contract changes.
            if !event.critical {
                continue;
            }
            let message = event.message;
            cx.update(|cx| {
                // Find any active MultiWorkspace and show the toast on its
                // inner workspace. If no window is open, the toast is dropped —
                // the alert still lives in the logs and the regulation ledger.
                if let Some(window) = cx.active_window()
                    && let Some(multi_workspace) = window.downcast::<MultiWorkspace>()
                {
                    let _ = multi_workspace.update(cx, |multi_workspace, _, cx| {
                        let workspace = multi_workspace.workspace();
                        let _ = workspace.update(cx, |workspace, cx| {
                            workspace.show_toast(
                                Toast::new(
                                    NotificationId::unique::<KaskCriticalAlertToast>(),
                                    format!("hKask regulation alert: {message}"),
                                ),
                                cx,
                            );
                        });
                    });
                }
            });
        }
    })
    .detach();
}

struct RequestedPaths {
    paths: Vec<String>,
    reuses_windows: bool,
}

impl RequestedPaths {
    fn of_request(request: &OpenRequest) -> Option<Self> {
        let opens_local_paths = request.kind.is_none()
            && (!request.open_paths.is_empty() || !request.diff_paths.is_empty());
        opens_local_paths.then(|| Self {
            paths: request.open_paths.clone(),
            reuses_windows: !request.open_paths.is_empty()
                && request.diff_paths.is_empty()
                && !request.dev_container
                && matches!(
                    request.open_behavior,
                    None | Some(cli::OpenBehavior::Default | cli::OpenBehavior::ExistingWindow)
                ),
        })
    }

    fn of_cli_request(request: &cli::CliRequest, cx: &App) -> Option<Self> {
        let cli::CliRequest::Open {
            urls,
            paths,
            diff_paths,
            diff_all,
            wait,
            open_behavior,
            env,
            cwd,
            ..
        } = request
        else {
            return None;
        };
        if *wait {
            return None;
        }
        if !urls.is_empty() {
            let request = OpenRequest::parse(
                RawOpenRequest {
                    urls: urls.clone(),
                    diff_paths: diff_paths.clone(),
                    diff_all: *diff_all,
                    dev_container: false,
                    wsl: None,
                    open_behavior: Some(*open_behavior),
                },
                cx,
            )
            .ok()?;
            return Self::of_request(&request);
        }
        if paths.is_empty()
            && diff_paths.is_empty()
            && *open_behavior != cli::OpenBehavior::AlwaysNew
        {
            return None;
        }
        let mut requested = paths.clone();
        if paths.is_empty()
            && !diff_paths.is_empty()
            && let Some(cwd) = cwd
        {
            requested.push(cwd.to_string_lossy().into_owned());
        }
        Some(Self {
            paths: requested,
            reuses_windows: !paths.is_empty()
                && diff_paths.is_empty()
                && env.is_none()
                && matches!(
                    open_behavior,
                    cli::OpenBehavior::Default | cli::OpenBehavior::ExistingWindow
                ),
        })
    }
}

struct RequestedProject {
    paths: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    repositories: PathList,
    joins_restored_windows: bool,
}

impl RequestedProject {
    async fn new(fs: &dyn Fs, db: &workspace::WorkspaceDb, requested: &RequestedPaths) -> Self {
        let paths = derive_paths_with_position(fs, &requested.paths)
            .await
            .into_iter()
            .map(|path| path.path)
            .collect::<Vec<_>>();
        let mut joins_restored_windows =
            requested.reuses_windows && !db.has_workspace_for_roots(&paths);
        for path in &paths {
            if fs.is_dir(path).await {
                joins_restored_windows = false;
            }
        }
        let paths = resolved_paths(fs, &paths).await;
        let roots = outermost_paths(&paths);
        let repositories = PathList::new(&repository_paths(fs, &roots).await);
        Self {
            paths,
            roots,
            repositories,
            joins_restored_windows,
        }
    }

    async fn opens(&self, fs: &dyn Fs, roots: &[PathBuf]) -> bool {
        if roots.is_empty() {
            return false;
        }
        let roots = resolved_paths(fs, roots).await;
        let outermost_roots = outermost_paths(&roots);
        if outermost_roots.iter().all(|root| self.paths.contains(root))
            && self.roots.iter().all(|path| outermost_roots.contains(path))
        {
            return true;
        }
        PathList::new(&repository_paths(fs, &roots).await) == self.repositories
    }

    async fn window_to_restore(
        &self,
        fs: &dyn Fs,
        mut multi_workspace: workspace::SerializedMultiWorkspace,
    ) -> Option<workspace::SerializedMultiWorkspace> {
        let saved = &multi_workspace.active_workspace;
        if saved.location != SerializedWorkspaceLocation::Local {
            return None;
        }
        if self.opens(fs, saved.paths.paths()).await {
            return None;
        }
        let mut project_groups = Vec::new();
        for group in std::mem::take(&mut multi_workspace.state.project_groups) {
            let key = ProjectGroupKey::from(group.clone());
            if !self.opens(fs, key.path_list().paths()).await {
                project_groups.push(group);
            }
        }
        multi_workspace.state.project_groups = project_groups;
        Some(multi_workspace)
    }
}

async fn restore_local_windows(
    app_state: &Arc<AppState>,
    requested: RequestedProject,
    mut restore_wait: &mut (impl FusedFuture<Output = ()> + Unpin),
    cx: &mut AsyncApp,
) -> bool {
    let fs = app_state.fs.clone();
    let mut windows_to_restore = cx
        .spawn({
            let app_state = app_state.clone();
            let fs = fs.clone();
            async move |cx| {
                let mut multi_workspaces = restorable_workspaces(cx, &app_state).await?;
                if requested.joins_restored_windows {
                    multi_workspaces.sort_by_key(|multi_workspace| {
                        let roots = multi_workspace.active_workspace.paths.paths();
                        requested
                            .paths
                            .iter()
                            .any(|path| roots.iter().any(|root| path.starts_with(root)))
                    });
                }
                let mut windows_to_restore = Vec::new();
                for multi_workspace in multi_workspaces {
                    windows_to_restore.extend(
                        requested
                            .window_to_restore(fs.as_ref(), multi_workspace)
                            .await,
                    );
                }
                Some(windows_to_restore)
            }
        })
        .fuse();
    let windows_to_restore = futures::select_biased! {
        windows_to_restore = windows_to_restore => windows_to_restore,
        () = restore_wait => return false,
    };

    let mut error_count = 0;
    let mut restored_in_time = true;
    for multi_workspace in windows_to_restore.into_iter().flatten() {
        let saved = multi_workspace.active_workspace;
        let state = multi_workspace.state;
        let restored_project = Rc::new(Cell::new(None));
        let project_created = cx.update(|cx| {
            cx.observe_new::<Project>({
                let restored_project = restored_project.clone();
                move |_, _, cx| {
                    if restored_project.get().is_none() {
                        restored_project.set(Some(cx.entity_id()));
                    }
                }
            })
        });
        let restoring =
            cx.update(|cx| workspace::open_saved_workspace(&saved, app_state.clone(), true, cx));
        drop(project_created);
        let mut restoring = restoring
            .then({
                let mut cx = cx.clone();
                let fs = fs.clone();
                let workspace_id = saved.workspace_id;
                async move |window| {
                    let window = window?;
                    workspace::restore_native_window_state(window, workspace_id, &mut cx);
                    workspace::apply_restored_multiworkspace_state(window, &state, fs, &mut cx)
                        .await;
                    anyhow::Ok(window)
                }
            })
            .boxed_local()
            .fuse();
        let restored = futures::select_biased! {
            restored = restoring => Some(restored),
            () = restore_wait => None,
        };
        match restored {
            Some(Ok(window)) => {
                window
                    .update(cx, |_, window, _| window.activate_window())
                    .log_err();
            }
            Some(Err(error)) => {
                log::error!("Failed to restore workspace: {error:#}");
                error_count += 1;
            }
            None => {
                let window = restored_project
                    .get()
                    .and_then(|project| cx.update(|cx| window_of_project(project, cx)));
                if let Some(window) = window {
                    window
                        .update(cx, |_, window, _| window.activate_window())
                        .log_err();
                    cx.spawn(async move |_| {
                        restoring.await.log_err();
                    })
                    .detach();
                }
                restored_in_time = false;
                break;
            }
        }
    }
    if error_count > 0 {
        let message = restore_errors_message(error_count);
        cx.update(|cx| show_toast_in_active_workspace(&message, cx));
    }
    restored_in_time
}

fn window_of_project(project: EntityId, cx: &App) -> Option<WindowHandle<MultiWorkspace>> {
    cx.windows()
        .into_iter()
        .filter_map(|window| window.downcast::<MultiWorkspace>())
        .find(|window| {
            window.read(cx).is_ok_and(|multi_workspace| {
                multi_workspace
                    .workspaces()
                    .any(|workspace| workspace.read(cx).project().entity_id() == project)
            })
        })
}

async fn resolved_paths(fs: &dyn Fs, paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut resolved = Vec::with_capacity(paths.len());
    for path in paths {
        let path = fs.canonicalize(path).await.unwrap_or_else(|_| path.clone());
        resolved.push(
            SanitizedPath::from_arc(Arc::from(path.as_path()))
                .as_path()
                .to_path_buf(),
        );
    }
    resolved
}

fn outermost_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| {
            !paths
                .iter()
                .any(|other| other != *path && path.starts_with(other))
        })
        .cloned()
        .collect()
}

async fn repository_paths(fs: &dyn Fs, paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut repositories = Vec::with_capacity(paths.len());
    for path in paths {
        repositories.push(
            match project::discover_root_repo_common_dir(path, fs).await {
                Some(common_dir) if !project::is_submodule_git_dir(&common_dir) => {
                    project::repo_identity_path(&common_dir, PathStyle::local()).to_path_buf()
                }
                _ => path.clone(),
            },
        );
    }
    repositories
}

fn restore_errors_message(error_count: usize) -> String {
    if error_count == 1 {
        "Failed to restore 1 workspace. Check logs for details.".to_string()
    } else {
        format!(
            "Failed to restore {} workspaces. Check logs for details.",
            error_count
        )
    }
}

fn show_toast_in_active_workspace(message: &str, cx: &mut App) -> bool {
    if let Some(window) = cx.active_window()
        && let Some(multi_workspace) = window.downcast::<MultiWorkspace>()
    {
        multi_workspace
            .update(cx, |multi_workspace, _, cx| {
                multi_workspace.workspace().update(cx, |workspace, cx| {
                    workspace.show_toast(
                        Toast::new(NotificationId::unique::<()>(), message.to_string()),
                        cx,
                    )
                });
            })
            .ok();
        return true;
    }
    false
}

fn handle_open_request(request: OpenRequest, app_state: Arc<AppState>, cx: &mut App) {
    if let Some(kind) = request.kind {
        match kind {
            OpenRequestKind::CliConnection(connection) => {
                cx.spawn(async move |cx| handle_cli_connection(connection, app_state, cx).await)
                    .detach();
            }
            OpenRequestKind::FocusApp => {
                cx.spawn(async move |cx| {
                    if workspace::activate_any_workspace_window(cx).is_some() {
                        return anyhow::Ok(());
                    }
                    restore_or_create_workspace(app_state, cx).await
                })
                .detach_and_log_err(cx);
            }
            OpenRequestKind::Extension { extension_id } => {
                cx.spawn(async move |cx| {
                    let workspace =
                        workspace::get_any_active_multi_workspace(app_state, cx.clone()).await?;
                    workspace.update(cx, |_, window, cx| {
                        window.dispatch_action(
                            Box::new(zed_actions::Extensions {
                                category_filter: None,
                                id: Some(extension_id),
                            }),
                            cx,
                        );
                    })
                })
                .detach_and_log_err(cx);
            }
            OpenRequestKind::AgentPanel {
                external_source_prompt,
            } => {
                cx.spawn(async move |cx| {
                    let multi_workspace =
                        workspace::get_any_active_multi_workspace(app_state, cx.clone()).await?;

                    let panels_task = multi_workspace.update(cx, |multi_workspace, _, cx| {
                        multi_workspace
                            .workspace()
                            .update(cx, |workspace, _| workspace.take_panels_task())
                    })?;
                    if let Some(task) = panels_task {
                        task.await.log_err();
                    }

                    multi_workspace.update(cx, |multi_workspace, window, cx| {
                        multi_workspace.workspace().update(cx, |workspace, cx| {
                            if let Some(panel) = workspace.focus_panel::<AgentPanel>(window, cx) {
                                panel.update(cx, |panel, cx| {
                                    panel.new_agent_thread_with_external_source_prompt(
                                        external_source_prompt,
                                        window,
                                        cx,
                                    );
                                });
                            } else {
                                log::warn!(
                                    "{ZED_URL_SCHEME}://agent received but the AgentPanel is not \
                                     registered (is `disable_ai` enabled?)"
                                );
                            }
                        });
                    })
                })
                .detach_and_log_err(cx);
            }
            OpenRequestKind::InstallSkill { content } => {
                cx.spawn(async move |cx| {
                    let multi_workspace =
                        workspace::get_any_active_multi_workspace(app_state, cx.clone()).await?;

                    multi_workspace.update(cx, |_multi_workspace, _window, cx| {
                        settings_ui::open_skill_creator(
                            settings_ui::pages::SkillCreatorOpenMode::Install { content },
                            Some(multi_workspace),
                            cx,
                        );
                    })
                })
                .detach_and_log_err(cx);
            }
            OpenRequestKind::DockMenuAction { index } => {
                cx.perform_dock_menu_action(index);
            }
            OpenRequestKind::BuiltinJsonSchema { schema_path } => {
                workspace::with_active_or_new_workspace(cx, |_workspace, window, cx| {
                    cx.spawn_in(window, async move |workspace, cx| {
                        let res = async move {
                            let json = app_state.languages.language_for_name("JSONC").await.ok();
                            let lsp_store = workspace.update(cx, |workspace, cx| {
                                workspace
                                    .project()
                                    .update(cx, |project, _| project.lsp_store())
                            })?;
                            let uri = format!("zed://schemas/{}", schema_path);
                            let json_schema_content =
                                json_schema_store::handle_schema_request(lsp_store, uri, cx)
                                    .await?;
                            let json_schema_value: serde_json::Value =
                                serde_json::from_str(&json_schema_content)
                                    .context("Failed to parse JSON Schema")?;
                            let json_schema_content =
                                serde_json::to_string_pretty(&json_schema_value)
                                    .context("Failed to serialize JSON Schema as JSON")?;
                            let buffer_task = workspace.update(cx, |workspace, cx| {
                                workspace.project().update(cx, |project, cx| {
                                    project.create_buffer(json, false, cx)
                                })
                            })?;

                            let buffer = buffer_task.await?;

                            workspace.update_in(cx, |workspace, window, cx| {
                                buffer.update(cx, |buffer, cx| {
                                    buffer.edit([(0..0, json_schema_content)], None, cx);
                                    buffer.edit(
                                        [(0..0, format!("// {} JSON Schema\n", schema_path))],
                                        None,
                                        cx,
                                    );
                                });

                                workspace.add_item_to_active_pane(
                                    Box::new(cx.new(|cx| {
                                        let mut editor =
                                            editor::Editor::for_buffer(buffer, None, window, cx);
                                        editor.set_read_only(true);
                                        editor
                                    })),
                                    None,
                                    true,
                                    window,
                                    cx,
                                );
                            })
                        }
                        .await;
                        res.context("Failed to open builtin JSON Schema").log_err();
                    })
                    .detach();
                });
            }
            OpenRequestKind::Setting { setting_path } => {
                // <app-scheme>://settings/languages/$(language)/tab_size  - DONT SUPPORT
                // <app-scheme>://settings/languages/Rust/tab_size  - SUPPORT
                // languages.$(language).tab_size
                // [ languages $(language) tab_size]
                cx.spawn(async move |cx| {
                    let workspace =
                        workspace::get_any_active_multi_workspace(app_state, cx.clone()).await?;

                    workspace.update(cx, |_, window, cx| match setting_path {
                        None => window.dispatch_action(Box::new(zed_actions::OpenSettings), cx),
                        Some(setting_path) => window.dispatch_action(
                            Box::new(zed_actions::OpenSettingsAt {
                                path: setting_path,
                                target: None,
                            }),
                            cx,
                        ),
                    })
                })
                .detach_and_log_err(cx);
            }
            OpenRequestKind::GitClone { repo_url } => {
                workspace::with_active_or_new_workspace(cx, |_workspace, window, cx| {
                    if window.is_window_active() {
                        clone_and_open(
                            repo_url,
                            cx.weak_entity(),
                            window,
                            cx,
                            Arc::new(|workspace: &mut workspace::Workspace, window, cx| {
                                workspace.focus_panel::<ProjectPanel>(window, cx);
                            }),
                        );
                        return;
                    }

                    let subscription = Rc::new(RefCell::new(None));
                    subscription.replace(Some(cx.observe_in(&cx.entity(), window, {
                        let subscription = subscription.clone();
                        let repo_url = repo_url;
                        move |_, workspace_entity, window, cx| {
                            if window.is_window_active() && subscription.take().is_some() {
                                clone_and_open(
                                    repo_url.clone(),
                                    workspace_entity.downgrade(),
                                    window,
                                    cx,
                                    Arc::new(|workspace: &mut workspace::Workspace, window, cx| {
                                        workspace.focus_panel::<ProjectPanel>(window, cx);
                                    }),
                                );
                            }
                        }
                    })));
                });
            }
            OpenRequestKind::GitCommit { sha } => {
                let base_open_options = zed::open_options_for_request(
                    request.open_behavior,
                    &workspace::SerializedWorkspaceLocation::Local,
                    cx,
                );
                cx.spawn(async move |cx| {
                    let paths_with_position =
                        derive_paths_with_position(app_state.fs.as_ref(), request.open_paths).await;
                    let (workspace, _results) = open_paths_with_positions(
                        &paths_with_position,
                        &[],
                        false,
                        app_state,
                        base_open_options,
                        cx,
                    )
                    .await?;

                    workspace
                        .update(cx, |multi_workspace, window, cx| {
                            multi_workspace
                                .workspace()
                                .clone()
                                .update(cx, |workspace, cx| {
                                    let Some(repo) =
                                        workspace.project().read(cx).active_repository(cx)
                                    else {
                                        log::error!("no active repository found for commit view");
                                        return Err(anyhow::anyhow!("no active repository found"));
                                    };

                                    git_ui::commit_view::CommitView::open(
                                        sha,
                                        repo.downgrade(),
                                        workspace.weak_handle(),
                                        Default::default(),
                                        window,
                                        cx,
                                    );
                                    Ok(())
                                })
                        })
                        .log_err();

                    anyhow::Ok(())
                })
                .detach_and_log_err(cx);
            }
        }

        return;
    }

    let mut task = None;
    let dev_container = request.dev_container;
    if !request.open_paths.is_empty() || !request.diff_paths.is_empty() {
        let app_state = app_state.clone();
        let base_open_options = zed::open_options_for_request(
            request.open_behavior,
            &workspace::SerializedWorkspaceLocation::Local,
            cx,
        );
        task = Some(cx.spawn(async move |cx| {
            let paths_with_position =
                derive_paths_with_position(app_state.fs.as_ref(), request.open_paths).await;
            let (_window, results) = open_paths_with_positions(
                &paths_with_position,
                &request.diff_paths,
                request.diff_all,
                app_state,
                workspace::OpenOptions {
                    open_in_dev_container: dev_container,
                    ..base_open_options
                },
                cx,
            )
            .await?;
            for result in results.into_iter().flatten() {
                if let Err(err) = result {
                    log::error!("Error opening path: {err:#}");
                }
            }
            anyhow::Ok(())
        }));
    }

    if let Some(task) = task {
        cx.spawn(async move |cx| {
            if let Err(err) = task.await {
                fail_to_open_window_async(err, cx);
            }
        })
        .detach();
    }
}

async fn authenticate(client: Arc<Client>, cx: &AsyncApp) -> Result<()> {
    if stdout_is_a_pty() {
        if client::IMPERSONATE_LOGIN.is_some() {
            client.sign_in_with_optional_connect(false, cx).await?;
        } else if client.has_credentials(cx).await {
            client.sign_in_with_optional_connect(true, cx).await?;
        }
    } else if client.has_credentials(cx).await {
        client.sign_in_with_optional_connect(true, cx).await?;
    }

    Ok(())
}

async fn system_id() -> Result<IdType> {
    let key_name = "system_id".to_string();
    let db = GlobalKeyValueStore::global();

    if let Ok(Some(system_id)) = db.read_kvp(&key_name) {
        return Ok(IdType::Existing(system_id));
    }

    let system_id = Uuid::new_v4().to_string();

    db.write_kvp(key_name, system_id.clone()).await?;

    Ok(IdType::New(system_id))
}

async fn installation_id(db: KeyValueStore) -> Result<IdType> {
    let legacy_key_name = "device_id".to_string();
    let key_name = "installation_id".to_string();

    // Migrate legacy key to new key
    if let Ok(Some(installation_id)) = db.read_kvp(&legacy_key_name) {
        db.write_kvp(key_name, installation_id.clone()).await?;
        db.delete_kvp(legacy_key_name).await?;
        return Ok(IdType::Existing(installation_id));
    }

    if let Ok(Some(installation_id)) = db.read_kvp(&key_name) {
        return Ok(IdType::Existing(installation_id));
    }

    let installation_id = Uuid::new_v4().to_string();

    db.write_kvp(key_name, installation_id.clone()).await?;

    Ok(IdType::New(installation_id))
}

pub(crate) async fn restore_or_create_workspace(
    app_state: Arc<AppState>,
    cx: &mut AsyncApp,
) -> Result<()> {
    if let Some(multi_workspaces) = restorable_workspaces(cx, &app_state).await {
        let mut error_count = 0;
        for multi_workspace in multi_workspaces {
            let result = match &multi_workspace.active_workspace.location {
                SerializedWorkspaceLocation::Local => {
                    restore_multiworkspace(multi_workspace, app_state.clone(), cx)
                        .await
                        .map(|_| ())
                }
            };

            if let Err(error) = result {
                log::error!("Failed to restore workspace: {error:#}");
                error_count += 1;
            }
        }

        if error_count > 0 {
            let message = restore_errors_message(error_count);

            // Try to find an active workspace to show the toast
            let toast_shown = cx.update(|cx| show_toast_in_active_workspace(&message, cx));

            // If we couldn't show a toast (no windows opened successfully),
            // open a fallback empty workspace and show the error there
            if !toast_shown {
                log::error!("All workspace restorations failed. Opening fallback empty workspace.");
                cx.update(|cx| {
                    workspace::open_new(
                        Default::default(),
                        app_state.clone(),
                        cx,
                        |workspace, _window, cx| {
                            workspace.show_toast(
                                Toast::new(NotificationId::unique::<()>(), message),
                                cx,
                            );
                        },
                    )
                })
                .await?;
            }
        }

        // If the user cancelled a failed remote connection at startup,
        // open_remote_project returns Ok but removes the window, so error_count
        // stays 0 and the toast fallback above does not trigger. Without this
        // check, Zed would exit silently.
        if cx.update(|cx| cx.windows().is_empty()) {
            cx.update(|cx| {
                workspace::open_new(
                    Default::default(),
                    app_state.clone(),
                    cx,
                    |workspace, window, cx| {
                        let restore_on_startup =
                            WorkspaceSettings::get_global(cx).restore_on_startup;
                        match restore_on_startup {
                            workspace::RestoreOnStartupBehavior::Launchpad => {}
                            _ => {
                                Editor::new_file(workspace, &Default::default(), window, cx);
                            }
                        }
                    },
                )
            })
            .await?;
        }
    } else {
        cx.update(|cx| {
            workspace::open_new(
                Default::default(),
                app_state,
                cx,
                |workspace, window, cx| {
                    let restore_on_startup = WorkspaceSettings::get_global(cx).restore_on_startup;
                    match restore_on_startup {
                        workspace::RestoreOnStartupBehavior::Launchpad => {}
                        _ => {
                            Editor::new_file(workspace, &Default::default(), window, cx);
                        }
                    }
                },
            )
        })
        .await?;
    }

    Ok(())
}

async fn restorable_workspaces(
    cx: &mut AsyncApp,
    app_state: &Arc<AppState>,
) -> Option<Vec<workspace::SerializedMultiWorkspace>> {
    let locations = restorable_workspace_locations(cx, app_state).await?;
    Some(cx.update(|cx| workspace::read_serialized_multi_workspaces(locations, cx)))
}

pub(crate) async fn restorable_workspace_locations(
    cx: &mut AsyncApp,
    app_state: &Arc<AppState>,
) -> Option<Vec<SessionWorkspace>> {
    let (mut restore_behavior, db) = cx.update(|cx| {
        (
            WorkspaceSettings::get(None, cx).restore_on_startup,
            workspace::WorkspaceDb::global(cx),
        )
    });

    let session_handle = app_state.session.clone();
    let (last_session_id, last_session_window_stack) = cx.update(|cx| {
        let session = session_handle.read(cx);

        (
            session.last_session_id().map(|id| id.to_string()),
            session.last_session_window_stack(),
        )
    });

    if last_session_id.is_none()
        && matches!(
            restore_behavior,
            workspace::RestoreOnStartupBehavior::LastSession
        )
    {
        restore_behavior = workspace::RestoreOnStartupBehavior::LastWorkspace;
    }

    match restore_behavior {
        workspace::RestoreOnStartupBehavior::LastWorkspace => {
            workspace::last_opened_workspace_location(&db, app_state.fs.as_ref())
                .await
                .map(|(workspace_id, location, paths)| {
                    vec![SessionWorkspace {
                        workspace_id,
                        location,
                        paths,
                        window_id: None,
                    }]
                })
        }
        workspace::RestoreOnStartupBehavior::LastSession => {
            if let Some(last_session_id) = last_session_id {
                let ordered = last_session_window_stack.is_some();

                let mut locations = workspace::last_session_workspace_locations(
                    &db,
                    &last_session_id,
                    last_session_window_stack,
                    app_state.fs.as_ref(),
                )
                .await
                .filter(|locations| !locations.is_empty());

                // Since last_session_window_order returns the windows ordered front-to-back
                // we need to open the window that was frontmost last.
                if ordered && let Some(locations) = locations.as_mut() {
                    locations.reverse();
                }

                locations
            } else {
                None
            }
        }
        _ => None,
    }
}

fn init_paths() -> HashMap<io::ErrorKind, Vec<&'static Path>> {
    [
        paths::config_dir(),
        paths::extensions_dir(),
        paths::languages_dir(),
        paths::debug_adapters_dir(),
        paths::database_dir(),
        paths::logs_dir(),
        paths::temp_dir(),
        paths::hang_traces_dir(),
    ]
    .into_iter()
    .fold(HashMap::default(), |mut errors, path| {
        if let Err(e) = std::fs::create_dir_all(path) {
            errors.entry(e.kind()).or_insert_with(Vec::new).push(path);
        }
        errors
    })
}

fn parse_kask_data_dir_from_jsonc(content: &str) -> Option<String> {
    if content.trim().is_empty() {
        return None;
    }
    let parsed = settings::parse_json_with_comments::<serde_json::Value>(content).ok()?;
    let raw = parsed.get("kask")?.get("data_dir")?.as_str()?.trim();
    (!raw.is_empty()).then(|| raw.to_string())
}

fn extract_bootstrap_kask_data_dir(
    global_settings_content: Option<&str>,
    user_settings_content: Option<&str>,
) -> Option<PathBuf> {
    let raw = user_settings_content
        .and_then(parse_kask_data_dir_from_jsonc)
        .or_else(|| global_settings_content.and_then(parse_kask_data_dir_from_jsonc))?;
    let expanded = PathBuf::from(shellexpand::tilde(&raw).as_ref());
    if expanded.is_absolute() {
        Some(expanded)
    } else {
        std::path::absolute(&expanded).ok()
    }
}

fn parse_proc_status_single_threaded(status_text: &str) -> Option<bool> {
    status_text.lines().find_map(|line| {
        let count = line
            .strip_prefix("Threads:")?
            .trim()
            .parse::<usize>()
            .ok()?;
        Some(count == 1)
    })
}

fn is_process_single_threaded() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|status| parse_proc_status_single_threaded(&status))
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

/// Initialize process-level Kask environment defaults (`HKASK_DATA_DIR`,
/// `HKASK_CURATOR_DB`, `HKASK_CURATOR_WEBID`) strictly once at early `main()`
/// startup BEFORE `zlog`, `rayon`, `gpui`, or `tokio` spawn any worker threads
/// (S175-F02, S175-F03).
fn bootstrap_kask_process_env_single_threaded() {
    if !is_process_single_threaded() {
        eprintln!("Skipping Kask process env bootstrap: process is already multi-threaded");
        return;
    }

    let global_text = std::fs::read_to_string(paths::global_settings_file()).ok();
    let user_text = std::fs::read_to_string(paths::settings_file()).ok();
    let settings_data_dir =
        extract_bootstrap_kask_data_dir(global_text.as_deref(), user_text.as_deref());

    // SAFETY: Verified single-threaded above (`Threads: 1` in `/proc/self/status`
    // on Linux, and invoked in `main()` before `zlog::init`, `rayon`,
    // `build_application`, or `kask_tokio_runtime` spawn any threads).
    unsafe {
        if let Some(ref data_dir) = settings_data_dir {
            std::env::set_var("HKASK_DATA_DIR", data_dir);
        }
        let effective_data_dir =
            settings_data_dir.unwrap_or_else(hkask_types::agent_paths::resolve_data_dir);
        if std::env::var("HKASK_CURATOR_DB")
            .ok()
            .is_none_or(|v| v.trim().is_empty())
        {
            let curator_db = effective_data_dir.join(hkask_types::agent_paths::agent_db("curator"));
            std::env::set_var("HKASK_CURATOR_DB", curator_db);
        }
        if std::env::var("HKASK_CURATOR_WEBID")
            .ok()
            .is_none_or(|v| v.trim().is_empty())
        {
            let curator_webid = hkask_types::WebID::from_persona(b"curator").to_string();
            std::env::set_var("HKASK_CURATOR_WEBID", curator_webid);
        }
    }
}

pub(crate) static FORCE_CLI_MODE: LazyLock<bool> = LazyLock::new(|| {
    let env_var = std::env::var(FORCE_CLI_MODE_ENV_VAR_NAME).ok().is_some();
    unsafe { std::env::remove_var(FORCE_CLI_MODE_ENV_VAR_NAME) };
    env_var
});

fn stdout_is_a_pty() -> bool {
    !*FORCE_CLI_MODE && io::stdout().is_terminal()
}

/// Mirror `PromptBuilder::resolve_dev_repo_path`: only a debug build launched
/// from an interactive PTY may read live `kask/registry/templates` from CWD.
/// Release builds and desktop-launcher invocations always use the host-seeded
/// template registry so an untrusted CWD cannot shadow deployed templates.
fn resolve_template_base_path(
    is_debug_build: bool,
    stdout_is_a_pty: bool,
    dev_templates_dir: Option<std::path::PathBuf>,
    seeded_templates_dir: std::path::PathBuf,
) -> std::path::PathBuf {
    if is_debug_build
        && stdout_is_a_pty
        && let Some(dev_dir) = dev_templates_dir
        && dev_dir.is_dir()
    {
        dev_dir
    } else {
        seeded_templates_dir
    }
}

#[cfg(test)]
mod template_base_path_tests {
    use super::resolve_template_base_path;

    #[test]
    fn release_build_and_non_pty_ignore_cwd_templates() {
        let dev = tempfile::tempdir().unwrap();
        let seeded = tempfile::tempdir().unwrap();

        // Release build ignores existing CWD dev dir even on a PTY.
        assert_eq!(
            resolve_template_base_path(
                false,
                true,
                Some(dev.path().to_path_buf()),
                seeded.path().to_path_buf()
            ),
            seeded.path()
        );
        // Debug build without a PTY (e.g. desktop launcher) also ignores CWD.
        assert_eq!(
            resolve_template_base_path(
                true,
                false,
                Some(dev.path().to_path_buf()),
                seeded.path().to_path_buf()
            ),
            seeded.path()
        );
        // Debug build on a PTY uses the live CWD dev dir when present.
        assert_eq!(
            resolve_template_base_path(
                true,
                true,
                Some(dev.path().to_path_buf()),
                seeded.path().to_path_buf()
            ),
            dev.path()
        );
        // Missing CWD falls back to seeded even in debug PTY mode.
        assert_eq!(
            resolve_template_base_path(true, true, None, seeded.path().to_path_buf()),
            seeded.path()
        );
    }
}

#[derive(Parser, Debug)]
#[command(name = "zed", disable_version_flag = true, max_term_width = 100)]
struct Args {
    /// A sequence of space-separated paths or urls that you want to open.
    ///
    /// Use `path:line:row` syntax to open a file at a specific location.
    /// Non-existing paths and directories will ignore `:line:row` suffix.
    ///
    /// URLs can use the `file://` or application URL scheme, or be relative to the server URL.
    paths_or_urls: Vec<String>,

    /// Pairs of file paths to diff. Can be specified multiple times.
    /// When directories are provided, recurses into them and shows all changed files in a single multi-diff view.
    #[arg(long, action = clap::ArgAction::Append, num_args = 2, value_names = ["OLD_PATH", "NEW_PATH"])]
    diff: Vec<String>,

    /// Sets a custom directory for all user data (e.g., database, extensions, logs).
    ///
    /// This overrides the default platform-specific data directory location.
    /// On macOS, the default is `~/Library/Application Support/Zed`.
    /// On Linux/FreeBSD, the default is `$XDG_DATA_HOME/zed`.
    /// On Windows, the default is `%LOCALAPPDATA%\Zed`.
    #[arg(long, value_name = "DIR", verbatim_doc_comment)]
    user_data_dir: Option<String>,

    /// Verify Rust allocation tracking in the editor binary without opening an editor.
    #[cfg(feature = "memory-audit")]
    #[arg(long, hide = true)]
    allocation_counter_smoke: bool,

    /// Run a single rendered memory-audit smoke cycle in a fresh data directory.
    #[cfg(all(feature = "memory-audit", target_os = "linux"))]
    #[arg(
        long,
        hide = true,
        requires = "user_data_dir",
        conflicts_with = "allocation_counter_smoke"
    )]
    memory_audit_cycle: bool,

    /// Run three warm-up and twenty measured cycles in one isolated editor.
    #[cfg(all(feature = "memory-audit", target_os = "linux"))]
    #[arg(long, hide = true, requires = "user_data_dir", conflicts_with_all = ["allocation_counter_smoke", "memory_audit_cycle"])]
    memory_audit_batch: bool,

    /// The username and WSL distribution to use when opening paths. If not specified,
    /// Zed will attempt to open the paths directly.
    /// Prints system specs.
    ///
    /// Useful for submitting issues on GitHub when encountering a bug that
    /// prevents Zed from starting, so you can't run `zed: copy system specs to
    /// clipboard`
    #[arg(long)]
    system_specs: bool,

    /// Run zed in the foreground, only used on Windows, to match the behavior on macOS.
    #[arg(long)]
    #[cfg(target_os = "windows")]
    #[arg(hide = true)]
    foreground: bool,

    /// The dock action to perform. This is used on Windows only.
    #[arg(long)]
    #[cfg(target_os = "windows")]
    #[arg(hide = true)]
    dock_action: Option<usize>,

    /// Used for SSH/Git password authentication, to remove the need for netcat as a dependency,
    /// by having Zed act like netcat communicating over a Unix socket.
    #[arg(long)]
    #[cfg(not(target_os = "windows"))]
    #[arg(hide = true)]
    askpass: Option<String>,

    #[arg(long, hide = true)]
    dump_all_actions: bool,

    /// Output current environment variables as JSON to stdout
    #[arg(long, hide = true)]
    printenv: bool,
}

#[derive(Clone, Debug)]
enum IdType {
    New(String),
    Existing(String),
}

impl ToString for IdType {
    fn to_string(&self) -> String {
        match self {
            IdType::New(id) | IdType::Existing(id) => id.clone(),
        }
    }
}

fn parse_url_arg(arg: &str) -> String {
    match std::fs::canonicalize(Path::new(&arg)) {
        Ok(path) => format!("file://{}", path.display()),
        Err(_) => {
            if arg.starts_with("file://")
                || arg.starts_with(&format!("{ZED_URL_SCHEME}://"))
                || arg.starts_with("zed-cli://")
                || arg.starts_with("ssh://")
            {
                arg.into()
            } else {
                format!("file://{arg}")
            }
        }
    }
}

fn load_embedded_fonts(cx: &App) {
    let asset_source = cx.asset_source();
    let font_paths = asset_source.list("fonts").unwrap();
    let embedded_fonts = Mutex::new(Vec::new());
    let executor = cx.background_executor();

    cx.foreground_executor().block_on(executor.scoped(|scope| {
        for font_path in &font_paths {
            if !font_path.ends_with(".ttf") {
                continue;
            }

            scope.spawn(async {
                let font_bytes = asset_source.load(font_path).unwrap().unwrap();
                embedded_fonts.lock().push(font_bytes);
            });
        }
    }));

    cx.text_system()
        .add_fonts(embedded_fonts.into_inner())
        .unwrap();
}

#[cfg(target_os = "linux")]
fn prewarm_fonts(cx: &mut App) {
    let theme_settings = theme::theme_settings(cx);
    let ui_font = theme_settings.ui_font(cx).clone();
    let buffer_font = theme_settings.buffer_font(cx).clone();
    let mut fonts = vec![ui_font.clone(), buffer_font.clone()];
    let mut add_variant = |base_font: &gpui::Font, weight, style| {
        let mut font = base_font.clone();
        font.weight = weight;
        font.style = style;
        fonts.push(font);
    };

    for weight in [
        gpui::FontWeight::MEDIUM,
        gpui::FontWeight::SEMIBOLD,
        gpui::FontWeight::BOLD,
    ] {
        add_variant(&ui_font, weight, gpui::FontStyle::Normal);
    }
    add_variant(&ui_font, gpui::FontWeight::NORMAL, gpui::FontStyle::Italic);
    add_variant(
        &buffer_font,
        gpui::FontWeight::BOLD,
        gpui::FontStyle::Normal,
    );
    add_variant(
        &buffer_font,
        gpui::FontWeight::NORMAL,
        gpui::FontStyle::Italic,
    );
    add_variant(
        &buffer_font,
        gpui::FontWeight::BOLD,
        gpui::FontStyle::Italic,
    );

    let text_system = cx.text_system().clone();
    cx.background_spawn(async move {
        text_system.prewarm_fonts(&fonts);
    })
    .detach();
}

/// Spawns a background task to load the user themes from the themes directory.
fn load_user_themes_in_background(fs: Arc<dyn fs::Fs>, cx: &mut App) {
    cx.spawn({
        let fs = fs.clone();
        async move |cx| {
            let theme_registry = cx.update(|cx| ThemeRegistry::global(cx));
            let themes_dir = paths::themes_dir().as_ref();
            match fs
                .metadata(themes_dir)
                .await
                .ok()
                .flatten()
                .map(|m| m.is_dir)
            {
                Some(is_dir) => {
                    anyhow::ensure!(is_dir, "Themes dir path {themes_dir:?} is not a directory")
                }
                None => {
                    fs.create_dir(themes_dir).await.with_context(|| {
                        format!("Failed to create themes dir at path {themes_dir:?}")
                    })?;
                }
            }

            let mut theme_paths = fs
                .read_dir(themes_dir)
                .await
                .with_context(|| format!("reading themes from {themes_dir:?}"))?;

            while let Some(theme_path) = theme_paths.next().await {
                let Some(theme_path) = theme_path.log_err() else {
                    continue;
                };
                let Some(bytes) = fs
                    .load_bytes(&theme_path)
                    .await
                    .with_context(|| format!("loading theme bytes from {theme_path:?}"))
                    .log_err()
                else {
                    continue;
                };

                load_user_theme(&theme_registry, &bytes).log_err();
            }

            cx.update(theme_settings::reload_theme);
            anyhow::Ok(())
        }
    })
    .detach_and_log_err(cx);
}

/// Spawns a background task to watch the themes directory for changes.
fn watch_themes(fs: Arc<dyn fs::Fs>, cx: &mut App) {
    use std::time::Duration;
    cx.spawn(async move |cx| {
        let (mut events, _) = fs
            .watch(paths::themes_dir(), Duration::from_millis(100))
            .await;

        while let Some(paths) = events.next().await {
            for event in paths {
                if fs
                    .metadata(&event.path)
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|m| !m.is_dir)
                {
                    let theme_registry = cx.update(|cx| ThemeRegistry::global(cx));
                    if let Some(bytes) = fs
                        .load_bytes(&event.path)
                        .await
                        .with_context(|| format!("loading theme bytes from {:?}", event.path))
                        .log_err()
                        && load_user_theme(&theme_registry, &bytes).log_err().is_some()
                    {
                        cx.update(theme_settings::reload_theme);
                    }
                }
            }
        }
    })
    .detach()
}

#[cfg(debug_assertions)]
fn watch_languages(fs: Arc<dyn fs::Fs>, languages: Arc<LanguageRegistry>, cx: &mut App) {
    use std::time::Duration;

    cx.background_spawn(async move {
        let languages_src = Path::new("crates/grammars/src");
        let Some(languages_src) = fs.canonicalize(languages_src).await.log_err() else {
            return;
        };

        let (mut events, watcher) = fs.watch(&languages_src, Duration::from_millis(100)).await;

        // add subdirectories since fs.watch is not recursive on Linux
        if let Some(mut paths) = fs.read_dir(&languages_src).await.log_err() {
            while let Some(path) = paths.next().await {
                if let Some(path) = path.log_err()
                    && fs.is_dir(&path).await
                {
                    watcher.add(&path).log_err();
                }
            }
        }

        while let Some(event) = events.next().await {
            let has_language_file = event
                .iter()
                .any(|event| event.path.extension().is_some_and(|ext| ext == "scm"));
            if has_language_file {
                languages.reload();
            }
        }
    })
    .detach();
}

fn dump_all_gpui_actions() {
    #[derive(Debug, serde::Serialize)]
    struct ActionDef {
        name: &'static str,
        human_name: String,
        schema: Option<serde_json::Value>,
        deprecated_aliases: &'static [&'static str],
        deprecation_message: Option<&'static str>,
        documentation: Option<&'static str>,
    }
    let mut generator = settings::KeymapFile::action_schema_generator();
    let mut actions = gpui::generate_list_of_all_registered_actions()
        .map(|action| {
            let schema = (action.json_schema)(&mut generator)
                .map(|s| serde_json::to_value(s).expect("Failed to serialize action schema"));
            ActionDef {
                name: action.name,
                human_name: command_palette::humanize_action_name(action.name),
                schema,
                deprecated_aliases: action.deprecated_aliases,
                deprecation_message: action.deprecation_message,
                documentation: action.documentation,
            }
        })
        .collect::<Vec<ActionDef>>();

    actions.sort_by_key(|a| a.name);

    let schema_definitions = serde_json::to_value(generator.definitions())
        .expect("Failed to serialize schema definitions");

    let output = serde_json::json!({
        "actions": actions,
        "schema_definitions": schema_definitions,
    });

    io::Write::write(
        &mut std::io::stdout(),
        serde_json::to_string_pretty(&output).unwrap().as_bytes(),
    )
    .unwrap();
}

#[cfg(target_os = "windows")]
fn check_for_conpty_dll() {
    use windows::{
        Win32::{Foundation::FreeLibrary, System::LibraryLoader::LoadLibraryW},
        core::w,
    };

    if let Ok(hmodule) = unsafe { LoadLibraryW(w!("conpty.dll")) } {
        unsafe {
            FreeLibrary(hmodule)
                .context("Failed to free conpty.dll")
                .log_err();
        }
    } else {
        log::warn!("Failed to load conpty.dll. Terminal will work with reduced functionality.");
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use hkask_regulation::AlertSink;

    /// The `ToastAlertSink` → `spawn_alert_toast_drainer` channel bridge is
    /// the only integration point between the background tokio metacognition
    /// loop and the GPUI foreground toast dispatcher. This test pins the
    /// channel contract: a critical `AlertEvent` sent via the sink's
    /// `try_send` must be receivable by the drainer's `recv`. If the channel
    /// is closed, full, or the wrong type is sent, the alert would be
    /// silently dropped — the user would never see a critical regulation
    /// alert.
    ///
    /// This test does NOT exercise the GPUI toast dispatch (that requires a
    /// full `Workspace` fixture); it only verifies the channel hop that
    /// bridges the `Send + Sync` boundary.
    #[test]
    fn toast_alert_sink_channel_delivers_critical_events() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<hkask_regulation::AlertEvent>();
        let sink = ToastAlertSink::new(tx);

        // Non-critical alerts must be filtered by the sink — the drainer
        // should never see them.
        sink.on_alert(&hkask_regulation::AlertEvent {
            message: "warning".into(),
            critical: false,
        });
        assert!(
            rx.try_recv().is_err(),
            "non-critical alerts must not reach the channel"
        );

        // Critical alerts must be delivered.
        sink.on_alert(&hkask_regulation::AlertEvent {
            message: "well exhausted".into(),
            critical: true,
        });
        let event = rx
            .try_recv()
            .expect("critical alert should be receivable on the drainer side");
        assert_eq!(event.message, "well exhausted");
        assert!(event.critical);
    }

    /// When the drainer is dropped (app shutdown), the sink must not panic —
    /// `try_send` returns an error which the sink logs and swallows. This
    /// pins the best-effort contract: a shutting-down app must not crash on
    /// a late critical alert.
    #[test]
    fn toast_alert_sink_does_not_panic_when_channel_closed() {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<hkask_regulation::AlertEvent>();
        let sink = ToastAlertSink::new(tx);
        drop(rx); // simulate app shutdown

        // This must not panic — the error is logged and swallowed.
        sink.on_alert(&hkask_regulation::AlertEvent {
            message: "late alert".into(),
            critical: true,
        });
    }

    /// zed-kask: pinning test for the kask wiring functional units in `main.rs`.
    ///
    /// The kask wirings (F2–F25, see `kask/docs/reference/upstream-rebase-process.md` §4)
    /// are process-global hooks set during `main()`. Most cannot be exercised
    /// in a unit test without a full app init (they need `cx`, `app_state`,
    /// a resolved user, etc.). This test is a **compile-time + symbol-existence
    /// pin**: it asserts that the key wiring functions and types are accessible
    /// from the test module, so that removing any wiring (e.g., deleting
    /// `resolve_mcp_binary` or `sync_kask_mcp_servers`) breaks this test.
    ///
    /// Per the `.rules` trap "Tests must pin deliberate zed-kask deviations":
    /// every `// zed-kask:` marker must have a corresponding test. This test
    /// pins the functional units in `main.rs` whose symbols are reachable
    /// from a unit test. F8 (`<dyn fs::Fs>::set_global`) is a trait method
    /// call on an external value and cannot be pinned via `TypeId`; it is
    /// covered by the F2–F25 compile-time reachability of the `fs` value.
    // Pin the startup order at the composition root: an initial background
    // notification is useless if registries have no source to read yet.
    #[test]
    fn kask_tool_source_is_installed_before_initial_refresh() {
        let (_, wiring) = include_str!("main.rs")
            .split_once("let source = std::sync::Arc::new(ZedKaskToolSource {")
            .expect("managed tool source construction");
        let install = wiring
            .find("agent::set_kask_tool_source(source);")
            .expect("source installation");
        let start_refresh = wiring
            .find("tokio_handle.spawn(async move {")
            .expect("initial tool-surface refresh");
        assert!(
            install < start_refresh,
            "tool source must exist before its refresh task can notify registries"
        );
    }

    // zed-kask: D100 (M5 write side) — the provenance-routing pin, the one
    // chain link with no runtime surface reachable from a unit test: the
    // composition-root line that routes `KaskToolSource::invoke`'s explicit
    // host-set provenance parameter into the runtime's provenance-stamping
    // entry. Every other link of the thread→stream→source→runtime→wire
    // chain is behavior-pinned (`calling_provenance_is_captured_from_the_
    // threads_d100_mark`, `kask_server_tool_passes_the_calling_threads_
    // provenance`, hkask-mcp's `call_request_params_serialize_the_calling_
    // provenance_meta`); this one is pinned by source structure. If the
    // line ever drops the provenance argument or routes through the
    // un-stamped `McpRuntime::invoke`, the M5 write side silently degrades
    // to always-public `_meta`. Needles are split via `concat!` so this
    // test's own source cannot satisfy them (the D43 source-pin pattern).
    #[test]
    fn zed_kask_tool_source_routes_the_provenance_parameter_to_the_stamping_entry() {
        let (_, impl_tail) = include_str!("main.rs")
            .split_once("impl agent::KaskToolSource for ZedKaskToolSource {")
            .expect("the ZedKaskToolSource impl");
        // Bound the region to the impl block (the impl is followed by the
        // server-env helper; first-occurrence split, the precedent order).
        let (impl_block, _) = impl_tail
            .split_once("async fn kask_server_env")
            .expect("the impl block's end boundary");
        // Whitespace-insensitive: rustfmt may wrap the argument list.
        let normalized: String = impl_block.chars().filter(|c| !c.is_whitespace()).collect();
        let entry_needle = concat!(
            ".invoke_with_call_pro",
            "venance(&server_id,&tool,args,caller_webid,agent_identity,provenance"
        );
        assert!(
            normalized.contains(entry_needle),
            "the tool source must route its explicit provenance parameter into the \
             provenance-stamping entry — not the un-stamped McpRuntime::invoke path"
        );
    }

    // zed-kask: in-process memory tagging must obey the saved
    // Settings → Kask → Models classifier. `HKASK_CLASSIFIER_MODEL` is the
    // child/CLI delivery seam; reading it here let stale inherited startup
    // state override a later operator choice. This source pin complements the
    // behavioral resolver tests in kask_bridge.
    #[test]
    fn kask_host_classifier_uses_the_saved_setting_not_process_env() {
        let source = include_str!("main.rs");
        let helper_needle = concat!("classifier_model_", "for_host()");
        assert!(
            source.contains(helper_needle),
            "the in-process memory port must resolve its classifier from Kask settings"
        );
        let env_override_needle = concat!("std::env::var(\"HKASK_", "CLASSIFIER_MODEL\")");
        assert!(
            !source.contains(env_override_needle),
            "the host process must not let inherited HKASK_CLASSIFIER_MODEL override the saved setting"
        );
    }

    // zed-kask: P7h — the restart baseline must be recorded at restart
    // INITIATION (in the decision loop, before the async stop/start is
    // spawned), not after the async start completes; recording only on
    // completion let the 2026-10-02 startup's overlapping syncs each
    // re-restart the same server (portfolio 4× in 13 s). Source-structure
    // pin: the baseline insert sits between the env-changed branch and the
    // to_restart push. Needles are split via concat! so this test's own
    // source cannot satisfy them (the D43 source-pin pattern).
    #[test]
    fn kask_restart_baseline_is_recorded_at_initiation() {
        let source = include_str!("main.rs");
        let branch_needle = concat!("} else if previous != e", "nv {");
        let insert_needle = concat!(".insert(server_id.to_string(), env", ".clone())");
        let push_needle = concat!("to_restart.push((server_id, ser", "ver, previous, env))");
        let branch = source
            .find(branch_needle)
            .expect("env-changed restart branch");
        let insert = source[branch..]
            .find(insert_needle)
            .expect("baseline insert in the restart branch");
        let push = source[branch..].find(push_needle).expect("to_restart push");
        assert!(
            insert < push,
            "the baseline must be recorded before the restart is queued"
        );
    }

    // zed-kask: the deferred kask wiring task runs on the foreground
    // executor, so a database open inside it freezes the window for as long
    // as the open takes — 0.2–1.5 s per start at normal CPU speed, 61 s
    // under the 2026-11-10 frequency clamp (hang record, the task spawned
    // after `app_state_for_deferred`). Each open is handed to the background
    // executor instead. No harness reaches the composition root, so this is
    // a source pin; needles are split via `concat!` so this test's own
    // source cannot satisfy them.
    #[test]
    fn kask_startup_database_opens_run_off_the_foreground() {
        let source = include_str!("main.rs");
        let (_, tail) = source
            .split_once("let provision_result = cx")
            .expect("the deferred kask wiring task");
        let (wiring, _) = tail
            .split_once("// D1/D3: Model-dependent kask wiring.")
            .expect("the end of the storage wiring");
        // The archive open/hydration moved into the idempotent upgrade
        // helper shared by the first pass and the recovery retry; include
        // its body in the same foreground-open audit.
        let (_, helper_tail) = source
            .split_once("async fn upgrade_regulation_archive(")
            .expect("the archive upgrade helper");
        let (helper, _) = helper_tail
            .split_once("/// Re-run provision → open → upgrade")
            .expect("the retry helper after the upgrade");
        let search_space = format!("{wiring}\n{helper}");
        let on_foreground: Vec<&str> = [
            concat!("kask_bridge::CuratorStoreHandle::", "open("),
            concat!("kask_bridge::hydrate_", "operator_feedback("),
            concat!("kask_bridge::RealMemory", "Port::new("),
            concat!("kask_bridge::BridgeExperimentation", "HealthSource::open("),
            concat!("kask_bridge::Goal", "Host::open("),
        ]
        .into_iter()
        .filter(|needle| {
            let call = search_space.find(needle).expect(needle);
            let lead_in_start = (call.saturating_sub(400)..=call)
                .find(|index| search_space.is_char_boundary(*index))
                .unwrap_or(call);
            !search_space[lead_in_start..call].contains(".background_spawn(")
        })
        .collect();
        assert!(
            on_foreground.is_empty(),
            "these database opens run on the foreground executor: {on_foreground:?}"
        );
    }

    // zed-kask: R5c — the archive upgrade must be recoverable when the
    // credential plane was wedged at boot. The retry is a dedicated task
    // keyed on the sweep's recovery signal, not a settings observer (which
    // would re-provision on every settings change), and it must not block
    // the rest of the deferred wiring.
    #[test]
    fn regulation_archive_retry_is_keyed_on_the_recovery_signal() {
        let source = include_str!("main.rs");
        let (_, retry_tail) = source
            .split_once("fn spawn_regulation_archive_retry(")
            .expect("the archive retry spawn");
        let (retry_fn, _) = retry_tail
            .split_once("fn arm_startup_credential_recovery(")
            .expect("the recovery sweep after the retry");
        assert!(
            retry_fn.contains(concat!("recovery_signal", ".notified().await")),
            "the retry must wait on the dedicated recovery signal"
        );
        assert!(
            retry_fn.contains(concat!(
                "provision_and_upgrade_",
                "regulation_archive(cx, &wiring)"
            )),
            "the retry must re-run provision → open → upgrade"
        );
        assert!(
            !retry_fn.contains(".observe("),
            "the retry must not be driven by raw settings observers"
        );

        let (_, arm_tail) = source
            .split_once("fn arm_startup_credential_recovery(")
            .expect("the recovery sweep");
        let (arm_fn, _) = arm_tail
            .split_once("/// Reconcile the app-level")
            .expect("the end of the recovery sweep");
        assert!(
            arm_fn.contains(concat!("archive_recovery_signal", ".notify_one()")),
            "FireNotify must fire the archive retry signal"
        );
    }

    #[test]
    fn regulation_archive_retry_does_not_block_the_deferred_wiring() {
        let source = include_str!("main.rs");
        let (_, tail) = source
            .split_once("let provision_result = cx")
            .expect("the deferred kask wiring task");
        let (wiring, _) = tail
            .split_once("// D1/D3: Model-dependent kask wiring.")
            .expect("the end of the storage wiring");
        let first_pass = wiring
            .find(concat!(
                "upgrade_regulation_archive(cx, &archive_",
                "wiring, passphrase.clone())"
            ))
            .expect("the first-pass archive upgrade");
        let retry = wiring
            .find(concat!("spawn_regulation_archive_", "retry("))
            .expect("the retry spawn");
        assert!(
            first_pass < retry,
            "the first-pass wiring stays in the provisioning Ok arm"
        );
        let after_retry = &wiring[retry..];
        let call_end = after_retry.find(';').expect("the retry call's end");
        assert!(
            !after_retry[..call_end].contains(".await"),
            "the retry must be spawned, not awaited — embedding/memory wiring cannot wait on it"
        );
    }

    #[test]
    fn kask_wiring_symbols_exist() {
        let _ = wire_kask_mcp_shutdown as fn(std::sync::Arc<hkask_mcp::McpRuntime>, &mut gpui::App);
        // F22: binary resolution now lives in the runtime's own
        // `resolve_mcp_binary` (spawn time) — the per-project descriptor path
        // that used main.rs's copy was deleted with the single-authority
        // migration (2026-08-29). Pinned by the runtime's tests.

        // F23: kask_server_env — must be accessible. Referencing the fn
        // name forces the compiler to resolve it; renaming or deleting it
        // breaks compilation here. The fn is async so we can't call it
        // without an AsyncApp, but the name reference pins its existence.
        let _ = kask_server_env;

        // F2: the kask tokio runtime is built via tokio::runtime::Builder —
        // assert the builder type is accessible (the runtime is built in main()).
        let _ = std::any::TypeId::of::<tokio::runtime::Builder>();

        // F3: AlertEvent and Alert Sink must be accessible (alert channel wiring).
        let _ = std::any::TypeId::of::<hkask_regulation::AlertEvent>();

        // F4: algedonic threshold → variety_max_deficit mapping. The constant
        // DEFAULT_VARIETY_MAX_DEFICIT is the scaling base; removing it breaks
        // the F4 wiring in main(). Reading the const value pins it (a const
        // is not a type — `TypeId::of::<CONST>()` does not compile).
        let _ = hkask_regulation::DEFAULT_VARIETY_MAX_DEFICIT;

        // F5: kask-panel gas budget persona. KASK_PANEL_CALL_CAP is the
        // call cap seeded for the kask-panel persona; removing it breaks
        // the F5 wiring in main(). Reading the const value pins it.
        let _ = KASK_PANEL_CALL_CAP;

        // F6: CyberneticsLoop and MetacognitionLoop must be accessible.
        let _ = std::any::TypeId::of::<hkask_regulation::CyberneticsLoop>();
        let _ = std::any::TypeId::of::<hkask_regulation::MetacognitionLoop>();

        // F7: BridgeMetacognitionProvider — the metacognition provider hook.
        let _ = std::any::TypeId::of::<kask_bridge::BridgeMetacognitionProvider>();

        // F9: KaskSettings must be accessible.
        let _ = std::any::TypeId::of::<kask_bridge::KaskSettings>();

        // F10: curator.always_on gating field — the setting that gates tick cycles.
        // Pinning the field type via KaskCuratorSettings ensures the struct
        // and its always_on field exist; removing the field breaks compilation.
        let _ = std::any::TypeId::of::<kask_bridge::KaskCuratorSettings>();

        // F6: McpRuntime must be accessible.
        let _ = std::any::TypeId::of::<hkask_mcp::McpRuntime>();
        let _ = agent::set_kask_artifacts_dir_override as fn(Option<std::path::PathBuf>);

        // F25: sync_kask_mcp_runtime_servers — must be accessible as a fn
        // item (not just a function pointer type). Referencing the fn value
        // pins both its existence and its name; renaming or deleting it
        // breaks compilation here. The `Arc<AtomicBool>` parameter is the
        // D45 launch-pass-complete latch (load/unload gating).
        let _ = sync_kask_mcp_runtime_servers
            as fn(
                std::sync::Arc<hkask_mcp::McpRuntime>,
                std::sync::Arc<
                    std::sync::Mutex<std::collections::HashMap<String, hkask_types::ServerEnv>>,
                >,
                std::sync::Arc<std::sync::atomic::AtomicBool>,
                &mut gpui::App,
            );

        // D8: wire_kask_inference_stack — the inference-stack wiring helper
        // called by both the deferred task and the model-resolved re-wire
        // subscription. Pinning the fn pointer pins its existence, name, and
        // signature; renaming or deleting it breaks compilation here. The
        // `Arc<AtomicBool>` parameter is the D45 launch-pass-complete latch;
        // the return type is the re-wire's latch input — which model the
        // stack was wired to (the fallback retry, 2026-10-26).
        let _ = wire_kask_inference_stack
            as fn(
                &kask_bridge::KaskSettings,
                &std::sync::Arc<tokio::sync::RwLock<hkask_regulation::CyberneticsLoop>>,
                Option<kask_bridge::LanguageModelEmbeddingPort>,
                std::sync::Arc<hkask_mcp::McpRuntime>,
                std::sync::Arc<
                    std::sync::Mutex<std::collections::HashMap<String, hkask_types::ServerEnv>>,
                >,
                std::sync::Arc<std::sync::atomic::AtomicBool>,
                &mut gpui::App,
            ) -> InferenceStackWiring;

        // If this test compiles, the functional units' key symbols are
        // present. Removing any wiring function/type breaks compilation here.
    }

    /// D51-1: the fn-pointer pin above proves `wire_kask_mcp_shutdown`
    /// exists; this proves `main()` actually calls it. `concat!` keeps the
    /// needle out of this test's own source so the pin cannot satisfy itself.
    #[test]
    fn quit_wiring_call_site_is_pinned() {
        let source = include_str!("main.rs");
        let needle = concat!("wire_kask_mcp_shutdown", "(mcp_runtime.clone(), cx);");
        assert!(
            source.contains(needle),
            "main.rs must call wire_kask_mcp_shutdown(mcp_runtime.clone(), cx); (D51)"
        );
    }

    // The hosted globals have no external harness. GPUI's
    // `embedded_handle_shutdown_preserves_pending_observers` pins the external
    // polling contract; these composition-root pins keep a blocking loop from
    // defeating it. Needles are split so this test cannot satisfy itself.
    #[test]
    fn hosted_shutdown_returns_control_when_observers_are_pending() {
        let source = include_str!("main.rs");
        let (_, tail) = source
            .split_once(concat!("pub fn stop_", "hosted() -> bool {"))
            .expect("hosted shutdown function");
        let (body, _) = tail
            .split_once("\n}\n\n/// Runs `f`")
            .expect("end of hosted shutdown function");
        assert!(
            !body.contains(concat!("loop ", "{")),
            "pending observers must return control to the external run loop"
        );
        assert!(
            !body.contains(concat!("std::thread::", "sleep")),
            "hosted shutdown must not sleep on the calling/UI thread"
        );
        assert!(
            body.contains("ObserversPending") && body.contains("false"),
            "pending observers must retain hosted state and report incomplete shutdown"
        );
    }

    #[test]
    fn mcp_quit_retry_yields_to_the_foreground_executor() {
        let source = include_str!("main.rs");
        let (_, tail) = source
            .split_once(concat!("fn wire_kask_mcp_", "shutdown"))
            .expect("MCP quit observer wiring");
        let (body, _) = tail
            .split_once("\n}\n\n// zed-kask: D3/D8")
            .expect("end of MCP quit observer wiring");
        assert!(
            !body.contains(concat!("handle.", "block_on")),
            "MCP cleanup retry must not block the foreground executor"
        );
        assert!(
            body.contains(concat!("handle.", "spawn(")),
            "each MCP cleanup attempt must run as an awaited Tokio task"
        );
        assert!(
            !body.contains(concat!("tokio::time::", "sleep(")),
            "retry backoff must not construct a Tokio timer outside runtime context"
        );
        assert!(
            body.contains("background") && body.contains(".timer(") && body.contains(").await"),
            "retry backoff must yield on the GPUI background executor"
        );
    }

    #[test]
    fn kask_settings_read_after_watch_settings_files() {
        let (_, main_body) = include_str!("main.rs")
            .split_once("app.run(move |cx| {")
            .expect("app.run block in main()");
        let (startup_body, _) = main_body
            .split_once("impl agent::KaskToolSource")
            .expect("end of main()");

        let watch_needle = concat!("zed::watch_settings_", "files(");
        let kask_get_needle = concat!("kask_bridge::KaskSettings::get_", "global(");
        let watch_pos = startup_body
            .find(watch_needle)
            .expect("watch_settings_files call in app.run");
        let first_kask_get = startup_body
            .find(kask_get_needle)
            .expect("KaskSettings::get_global call in app.run");
        assert!(
            watch_pos < first_kask_get,
            "watch_settings_files ({watch_pos}) must load user/global settings before KaskSettings::get_global ({first_kask_get})"
        );

        let set_var_needle = concat!("std::env::set_", "var(");
        assert!(
            !startup_body.contains(set_var_needle),
            "app.run must never call std::env::set_var while worker threads are active (S175-F02)"
        );
    }

    #[test]
    fn bootstrap_kask_data_dir_honors_user_over_global_jsonc_and_proc_status() {
        assert_eq!(
            extract_bootstrap_kask_data_dir(
                Some("// global comment\n{\"kask\": {\"data_dir\": \"/global/kask\",},}"),
                Some("// user comment\n{\"kask\": {\"data_dir\": \"/user/kask\",},}"),
            ),
            Some(PathBuf::from("/user/kask"))
        );
        assert_eq!(
            extract_bootstrap_kask_data_dir(
                Some("{\"kask\": {\"data_dir\": \"/global/kask\"}}"),
                Some("{\"kask\": {\"data_dir\": \"\"}}"),
            ),
            Some(PathBuf::from("/global/kask"))
        );
        assert_eq!(extract_bootstrap_kask_data_dir(None, Some("{}")), None);
        let tilde_resolved = extract_bootstrap_kask_data_dir(
            None,
            Some("{\"kask\": {\"data_dir\": \"~/custom-kask-root\"}}"),
        )
        .expect("tilde data_dir resolves");
        assert!(tilde_resolved.is_absolute());
        assert!(tilde_resolved.ends_with("custom-kask-root"));

        assert_eq!(
            parse_proc_status_single_threaded("Name:\tzed-kask\nThreads:\t1\n"),
            Some(true)
        );
        assert_eq!(
            parse_proc_status_single_threaded("Name:\tzed-kask\nThreads:\t4\n"),
            Some(false)
        );
    }
}
