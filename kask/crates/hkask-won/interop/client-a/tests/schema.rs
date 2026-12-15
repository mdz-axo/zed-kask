// expectation-contract: won-schema-contract
// contract-source: kask/crates/hkask-won/src/hkask_won.rs
// contract-sha256: 8ff21cd9697be96a76cd58c0b35256669d54fcf562df3e983b6f41864f0e9bf6
// expectation: Generated WoN events satisfy the six published JSON schemas.
// falsifier: Any generated event violates its schema.
// oracle: The published schema documents applied to generated event content.
// live-disturbance: Schema, generator, and event-serialization changes.
// retirement-trigger: The WoN schemas or generator are retired.
// authority: Operator testing protocol in kask/docs/reference/testing-protocol.md.

#[path = "support/scenario_io.rs"]
mod scenario_io;
#[path = "support/schema_support.rs"]
mod schema_support;

use scenario_io::*;
use schema_support::*;
use serde_json::{Value, json};

#[test]
fn generated_content_matches_the_six_schemas() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    for (event, schema) in [
        ("condition.json", "condition.schema.json"),
        ("offer.json", "offer.schema.json"),
        ("commit.json", "commit.schema.json"),
        ("submission.json", "submission.schema.json"),
        ("rubric-result.json", "rubric-result.schema.json"),
        ("escalation.json", "escalation.schema.json"),
    ] {
        let content = event_content(dir.path(), event);
        let errors = schema_errors(schema, &content);
        assert!(errors.is_empty(), "{event} failed {schema}: {errors:?}");
    }
}

#[test]
fn commit_requires_exactly_one_pinned_source() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    let mut content = event_content(dir.path(), "commit.json");

    let mut both = content.clone();
    both["archival_bundle"] = json!({"uri": "bundle.json", "sha256": "00".repeat(32)});
    assert!(!schema_errors("commit.schema.json", &both).is_empty());

    content.as_object_mut().unwrap().remove("pinned_events");
    assert!(!schema_errors("commit.schema.json", &content).is_empty());
}

#[test]
fn commit_requires_exactly_one_presigned_tx_set_form() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    let mut content = event_content(dir.path(), "commit.json");

    let mut both = content.clone();
    both["presigned_tx_set"]["uri"] = json!("txset.json");
    both["presigned_tx_set"]["sha256"] = json!("00".repeat(32));
    assert!(!schema_errors("commit.schema.json", &both).is_empty());

    content["presigned_tx_set"] = json!({"uri": "txset.json", "sha256": "00".repeat(32)});
    assert!(schema_errors("commit.schema.json", &content).is_empty());
}

#[test]
fn closed_vocabularies_are_enforced() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");

    let mut rubric = event_content(dir.path(), "rubric-result.json");
    rubric["verdict"] = json!("maybe");
    assert!(!schema_errors("rubric-result.schema.json", &rubric).is_empty());

    let mut escalation = event_content(dir.path(), "escalation.json");
    escalation["issue"] = json!("griefing");
    assert!(!schema_errors("escalation.schema.json", &escalation).is_empty());

    let mut condition = event_content(dir.path(), "condition.json");
    condition["commission"]["schedule"] = json!("milestone");
    assert!(!schema_errors("condition.schema.json", &condition).is_empty());
}

#[test]
fn missing_required_content_fields_are_rejected() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    for (event, schema, pointer) in [
        ("condition.json", "condition.schema.json", "/delivery"),
        ("offer.json", "offer.schema.json", "/summary"),
        ("commit.json", "commit.schema.json", "/funding"),
        ("submission.json", "submission.schema.json", "/delivery"),
        (
            "rubric-result.json",
            "rubric-result.schema.json",
            "/rubrics",
        ),
        ("escalation.json", "escalation.schema.json", "/statement"),
    ] {
        let mut content = event_content(dir.path(), event);
        let key = pointer.trim_start_matches('/');
        content.as_object_mut().unwrap().remove(key);
        let errors = schema_errors(schema, &content);
        assert!(
            !errors.is_empty(),
            "{event} unexpectedly valid without {pointer}"
        );
    }
}

#[test]
fn transport_documents_have_schemas() {
    let dir = tempfile::tempdir().expect("temp dir");
    won_interop_a::generate(dir.path()).expect("scenario generates");
    let txset = read_json(dir.path(), "txset.json");
    let plaintext: Value = serde_json::from_str(txset["plaintext"].as_str().unwrap()).unwrap();
    assert!(schema_errors("presigned-tx-set.schema.json", &plaintext).is_empty());

    let bundle = json!(["{\"kind\":39101}", "{\"kind\":39102}"]);
    assert!(schema_errors("archival-bundle.schema.json", &bundle).is_empty());
    let bad = json!(["only-one"]);
    assert!(!schema_errors("archival-bundle.schema.json", &bad).is_empty());
}
