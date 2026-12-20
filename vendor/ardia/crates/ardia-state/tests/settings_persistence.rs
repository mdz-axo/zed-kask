use std::time::Duration;

use ardia_state::persistence::session::LoadOptions;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, BrowserStore, DataDir};

#[test]
fn settings_patch_survives_store_reopen_in_the_same_local_data_dir() {
    let dir = tempfile::tempdir().expect("a temporary Ardia data directory");
    let data = DataDir::new(dir.path());
    let literal = "https://settings-persistence.example/";

    {
        let (store, _report) =
            BrowserStore::open(data.clone(), LoadOptions::default()).expect("open the store");
        store
            .dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("newTabUrl", literal),
                from_sync: false,
            })
            .expect("write the literal settings patch");
        assert!(
            store.flush(Duration::from_secs(5)),
            "the settings write must reach the session file"
        );
    }

    let (reopened, _report) =
        BrowserStore::open(data, LoadOptions::default()).expect("reopen the same store");
    assert_eq!(reopened.snapshot().settings.new_tab_url, literal);
}
