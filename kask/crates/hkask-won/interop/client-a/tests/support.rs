// Each interop test binary pulls this module in with `mod support;` and
// uses only its own subset (scenario vs mutations), so unused-helper
// warnings are expected; the allow keeps clippy's -D warnings honest
// without deleting shared helpers.
#![allow(dead_code)]

pub mod scenario {
    use serde_json::Value;
    use std::path::Path;

    pub fn read_json(dir: &Path, name: &str) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join(name)).expect("read json"))
            .expect("parse json")
    }

    pub fn write_json(dir: &Path, name: &str, value: &Value) {
        std::fs::write(
            dir.join(name),
            serde_json::to_vec_pretty(value).expect("serialize"),
        )
        .expect("write json");
    }

    pub fn event_content(dir: &Path, name: &str) -> Value {
        let event = read_json(dir, name);
        serde_json::from_str(event["content"].as_str().expect("content string"))
            .expect("content json")
    }

    pub fn set_event_content(dir: &Path, name: &str, content: &Value) {
        let mut event = read_json(dir, name);
        event["content"] = Value::String(content.to_string());
        write_json(dir, name, &event);
    }

    pub fn validator(schema_file: &str) -> jsonschema::Validator {
        let text = match schema_file {
            "condition.schema.json" => hkask_won::CONDITION,
            "offer.schema.json" => hkask_won::OFFER,
            "commit.schema.json" => hkask_won::COMMIT,
            "submission.schema.json" => hkask_won::SUBMISSION,
            "rubric-result.schema.json" => hkask_won::RUBRIC_RESULT,
            "escalation.schema.json" => hkask_won::ESCALATION,
            "presigned-tx-set.schema.json" => hkask_won::PRESIGNED_TX_SET,
            "archival-bundle.schema.json" => hkask_won::ARCHIVAL_BUNDLE,
            other => panic!("unknown schema {other}"),
        };
        let schema: Value = serde_json::from_str(text).expect("schema json");
        jsonschema::validator_for(&schema).expect("schema compiles")
    }

    pub fn schema_errors(schema_file: &str, instance: &Value) -> Vec<String> {
        let validator = validator(schema_file);
        validator
            .iter_errors(instance)
            .map(|error| error.to_string())
            .collect()
    }
}

pub mod mutations {
    use super::scenario::*;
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

    pub fn failure_detail_contains(report: &Value, needle: &str) -> bool {
        report["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .any(|check| {
                check["pass"] == false
                    && check["detail"]
                        .as_str()
                        .is_some_and(|detail| detail.contains(needle))
            })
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
}
