use std::sync::Arc;

use ardia_app::{AppCoordinator, CoordinatorConfig, SettingsOpenEffect, ShellEffect};
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::{BrowserState, BrowserStore};
use ardia_ui::UtilityWindowKind;
use ardia_ui::settings::SettingsDestination;

fn coordinator() -> Arc<AppCoordinator> {
    let state = BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    );
    let store = Arc::new(BrowserStore::in_memory(
        state,
        IdGen::with_launch("settings-open-effects"),
    ));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    AppCoordinator::new(store, engine, CoordinatorConfig::default())
}

#[test]
fn settings_open_effects_are_extracted_without_disturbing_other_effects() {
    let app = coordinator();
    app.run_command("importBrowserData", None)
        .expect("queue the unrelated import effect");
    app.run_command("openSettings", None)
        .expect("queue the settings utility effect");
    app.run_command("openSettings", Some("appearance"))
        .expect("queue the settings destination effect");
    app.run_command("showOnboarding", None)
        .expect("queue the unrelated onboarding effect");

    let destination = SettingsDestination::from_section("appearance", None);
    let taken: Vec<SettingsOpenEffect> = app.take_settings_open_effects();
    assert_eq!(taken, vec![None, destination]);
    assert_eq!(
        app.take_effects(),
        vec![
            ShellEffect::OpenUtility(UtilityWindowKind::Import),
            ShellEffect::OpenUtility(UtilityWindowKind::Onboarding),
        ]
    );
}
