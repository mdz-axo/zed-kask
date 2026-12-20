mod common;

use std::sync::{Arc, OnceLock};

use ardia_app::coordinator::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, EngineError, GlobalCommand, MockBrowserEngine};
use log::{Level, LevelFilter, Log, Metadata, Record};
use parking_lot::Mutex;

struct LogCapture {
    records: Mutex<Vec<(Level, String)>>,
}

static CAPTURE: LogCapture = LogCapture {
    records: Mutex::new(Vec::new()),
};
static INIT_LOG: OnceLock<()> = OnceLock::new();

impl Log for LogCapture {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.target() == "ardia_app::coordinator"
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            self.records
                .lock()
                .push((record.level(), record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

fn clear_logs() {
    INIT_LOG.get_or_init(|| {
        log::set_logger(&CAPTURE).expect("install capture logger");
        log::set_max_level(LevelFilter::Debug);
    });
    CAPTURE.records.lock().clear();
}

fn logs(level: Level) -> Vec<String> {
    CAPTURE
        .records
        .lock()
        .iter()
        .filter(|(candidate, _)| *candidate == level)
        .map(|(_, message)| message.clone())
        .collect()
}

fn quit_hook_count() -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get("quit_asks_not_installed")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

fn start(launch: &str, error: EngineError) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
    let engine = Arc::new(MockBrowserEngine::started());
    engine.set_ask_before_terminating_error(Some(error));
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        Arc::new(common::fresh_store(launch)),
        shared,
        CoordinatorConfig::default(),
    );
    app.start();
    (app, engine)
}

#[test]
fn unsupported_quit_hook_is_not_counted_or_logged_as_error() {
    let _started = ardia_telemetry::test_client::start_isolated(true);
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    clear_logs();
    let _ = quit_hook_count();
    let (app, mock) = start(
        "unsupported-quit-hook",
        EngineError::Unsupported("injected test capability boundary"),
    );
    assert!(app.is_started());
    assert!(
        mock.calls()
            .contains(&MockCall::Global(GlobalCommand::AskBeforeTerminating))
    );
    assert_eq!(quit_hook_count(), 0);
    assert!(
        logs(Level::Debug)
            .iter()
            .any(|message| message.contains("no system quit hook"))
    );
    assert!(
        logs(Level::Error).is_empty(),
        "unexpected coordinator ERROR logs: {:?}",
        logs(Level::Error)
    );
}

#[test]
fn other_quit_hook_errors_keep_count_and_error_log() {
    let _started = ardia_telemetry::test_client::start_isolated(true);
    let _scope = ardia_app::control_scope::ControlScope::isolated();
    clear_logs();
    let _ = quit_hook_count();
    let (_app, mock) = start(
        "failed-quit-hook",
        EngineError::failed("injected test failure"),
    );
    assert!(
        mock.calls()
            .contains(&MockCall::Global(GlobalCommand::AskBeforeTerminating))
    );
    assert_eq!(quit_hook_count(), 1);
    assert!(
        logs(Level::Error)
            .iter()
            .any(|message| message.contains("injected test failure"))
    );
}
