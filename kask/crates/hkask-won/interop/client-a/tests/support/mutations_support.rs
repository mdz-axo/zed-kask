use super::scenario_io::{event_content, read_json};
use nostr::event::FinalizeEvent;
use nostr::prelude::{EventBuilder, Keys, Kind, Tag, Timestamp};
use serde_json::{Value, json};
use std::path::Path;

pub fn generate_with(
    dir: &Path,
    archival_bundle: bool,
    external_txset: bool,
    legacy_p_tag_roles: bool,
) {
    generate_with_options(
        dir,
        won_interop_a::ScenarioOptions {
            archival_bundle,
            external_txset,
            legacy_p_tag_roles,
            ..Default::default()
        },
    );
}

pub fn generate_with_options(dir: &Path, options: won_interop_a::ScenarioOptions) {
    won_interop_a::generate_with_options(dir, options).expect("scenario generates");
}

pub fn report(dir: &Path, name: &str) -> Value {
    read_json(dir, name)
}

pub fn check_passed(report: &Value, name: &str) -> bool {
    report["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .any(|check| check["check"] == name && check["pass"] == true)
}

/// Generate the default scenario, verify it with the caller's harness,
/// and assert one named negative check passed. Shared by both interop
/// clients' mutation suites so the three fee/dust cases stay one copy.
pub fn assert_negative_check(
    verify: fn(&Path) -> anyhow::Result<()>,
    report_name: &str,
    check: &str,
) {
    let dir = tempfile::tempdir().expect("temp dir");
    generate_with(dir.path(), false, false, false);
    verify(dir.path()).expect("valid scenario verifies");
    let report = report(dir.path(), report_name);
    assert!(check_passed(&report, check));
}

pub fn write_stale_condition(dir: &Path) {
    let keys = read_json(dir, "keys.json");
    let offeror =
        Keys::parse(keys["nostr"]["offeror"].as_str().expect("offeror key")).expect("keys");
    let mut content = event_content(dir, "condition.json");
    content["commission"]["amount"] = json!(1);
    let event = EventBuilder::new(Kind::from_u16(39101), content.to_string())
        .tags([
            Tag::parse(vec![String::from("d"), String::from("won-video-001")]).expect("d tag"),
            Tag::parse(vec![String::from("t"), String::from("won-condition")]).expect("t tag"),
        ])
        .custom_created_at(Timestamp::from_secs(1_767_139_201))
        .finalize(&offeror)
        .expect("sign stale condition");
    std::fs::write(dir.join("condition.json"), event.as_json()).expect("write stale condition");
}
