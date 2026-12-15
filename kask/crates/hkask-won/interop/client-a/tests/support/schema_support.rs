use serde_json::Value;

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
