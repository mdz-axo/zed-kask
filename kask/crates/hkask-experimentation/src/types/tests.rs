use super::*;

#[test]
fn absent_reserved_keys_are_unknown() {
    assert_eq!(
        validate_eval_set_size(&serde_json::json!({"task_set": "fixed-5"})).unwrap(),
        None
    );
    assert_eq!(
        validate_eval_set_size(&serde_json::json!("prose fixed_task_set")).unwrap(),
        None
    );
    assert_eq!(
        validate_eval_set_size(&serde_json::json!([1, 2, 3])).unwrap(),
        None
    );
}

#[test]
fn canonical_declaration_computes_and_verifies_size() {
    let computed = validate_eval_set_size(&serde_json::json!({
        "eval_set_schema": "eval-set-v1",
        "eval_set_unit": "task",
        "eval_set_items": [{"id": "a"}, {"id": "b"}]
    }))
    .unwrap()
    .expect("canonical");
    assert_eq!(computed, (2, "task".to_string()));

    let verified = validate_eval_set_size(&serde_json::json!({
        "eval_set_schema": "eval-set-v1",
        "eval_set_unit": "task",
        "eval_set_items": [{"id": "a"}, {"id": "b"}],
        "eval_set_size": 2
    }))
    .unwrap()
    .expect("verified");
    assert_eq!(verified, (2, "task".to_string()));
}

#[test]
fn invalid_declarations_are_typed_errors() {
    for eval_set in [
        // A declared size outside the canonical shape is never stored.
        serde_json::json!({"eval_set_size": 12, "eval_set_unit": "task"}),
        serde_json::json!({"eval_set_unit": "task"}),
        serde_json::json!({"eval_set_items": [1, 2]}),
        // Wrong or missing schema version.
        serde_json::json!({
            "eval_set_schema": "eval-set-v2",
            "eval_set_unit": "task",
            "eval_set_items": [1]
        }),
        // Missing or invalid unit.
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_items": [1]
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "widgets",
            "eval_set_items": [1]
        }),
        // Items must be a non-empty array.
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": "two"
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": []
        }),
        // A declared size must match the counted items.
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 3
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 0
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 1.5
        }),
    ] {
        assert!(
            matches!(
                validate_eval_set_size(&eval_set),
                Err(ExperimentationError::EvalSetSizeInvalid(_))
            ),
            "{eval_set}"
        );
    }
}

#[test]
fn authority_class_uses_the_shared_rubric_vocabulary() {
    let mut rubric = Rubric {
        id: "r1".into(),
        description: "a rubric".into(),
        kind: RUBRIC_KIND_METRIC.into(),
        verification: RubricVerification::Contains { spec: "x".into() },
        authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.into()),
    };
    assert_eq!(rubric.authority_class(), Some(Authority::NamedHuman));

    rubric.authority = Some("self_certified_agent".into());
    assert_eq!(rubric.authority_class(), None);
}
