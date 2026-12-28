//! Shared assertions for tool-schema pin tests.
//!
//! Per-server test modules share the same two checks: every
//! registered tool publishes a closed input schema (`additionalProperties:
//! false`), and every closed-vocabulary property enumerates its values in
//! the live schema. The `$ref`-following navigation in particular drifted
//! between copies (one site did not follow `$ref` inside `anyOf` arms). One
//! implementation lives here; the servers pass their tool list in.

/// Assert no tool name, description, or serialized input schema contains
/// Unicode TAG-block characters (`U+E0000..=U+E007F`), which can conceal
/// invisible prompt-injection payloads in MCP approval views
/// (Rashidi 2026, arXiv:2607.05744v1).
pub fn assert_no_unicode_tag_concealment(tools: &[rmcp::model::Tool]) {
    fn has_tag_char(s: &str) -> bool {
        s.chars().any(|c| ('\u{E0000}'..='\u{E007F}').contains(&c))
    }

    let mut offenders = Vec::new();
    for tool in tools {
        if has_tag_char(tool.name.as_ref()) {
            offenders.push(format!("{}:name", tool.name));
        }
        if let Some(desc) = tool.description.as_deref()
            && has_tag_char(desc)
        {
            offenders.push(format!("{}:description", tool.name));
        }
        let serialized =
            serde_json::to_string(&tool.input_schema).expect("tool input schema serializes");
        if has_tag_char(&serialized) {
            offenders.push(format!("{}:input_schema", tool.name));
        }
    }
    assert!(
        offenders.is_empty(),
        "Unicode TAG-block concealment detected in MCP tool metadata: {offenders:?}"
    );
}

/// Assert every tool publishes `additionalProperties: false`, except the
/// names in `except` (e.g. a tool that takes no arguments at all).
pub fn assert_closed_schemas(tools: &[rmcp::model::Tool], except: &[&str]) {
    assert_no_unicode_tag_concealment(tools);
    for tool in tools {
        if except.contains(&tool.name.as_ref()) {
            continue;
        }
        let schema =
            serde_json::to_value(&tool.input_schema).expect("tool input schema serializes");
        assert_eq!(
            schema["additionalProperties"],
            serde_json::json!(false),
            "{} must refuse unknown arguments in its schema",
            tool.name
        );
    }
}

/// Assert every object schema with `properties` also sets
/// `additionalProperties: false`, at every nesting level.
///
/// `assert_closed_schemas` checks only the top level. This recursive form
/// catches a nested object that would silently accept undeclared arguments.
pub fn assert_closed_schemas_at_every_level(tools: &[rmcp::model::Tool]) {
    assert_no_unicode_tag_concealment(tools);
    fn open_objects(path: &str, schema: &serde_json::Value, open: &mut Vec<String>) {
        match schema {
            serde_json::Value::Object(object) => {
                if object.contains_key("properties")
                    && object.get("additionalProperties") != Some(&serde_json::Value::Bool(false))
                {
                    open.push(path.to_string());
                }
                for (key, value) in object {
                    open_objects(&format!("{path}/{key}"), value, open);
                }
            }
            serde_json::Value::Array(values) => {
                for (index, value) in values.iter().enumerate() {
                    open_objects(&format!("{path}/{index}"), value, open);
                }
            }
            _ => {}
        }
    }

    let mut open = Vec::new();
    for tool in tools {
        let schema =
            serde_json::to_value(&tool.input_schema).expect("tool input schema serializes");
        open_objects(&tool.name, &schema, &mut open);
    }
    assert!(
        open.is_empty(),
        "schemas that accept undeclared arguments: {open:?}"
    );
}

/// Navigate `path` within a tool's schema, following `$ref` pointers into
/// the schema's own `$defs` at every step (top level and inside `anyOf`
/// arms), and return the `enum` values carried there as strings.
///
/// Panics when the tool is not registered, a path segment is missing, or no
/// enum is found — these are pin tests, so a loud failure is the point.
pub fn enum_values(tools: &[rmcp::model::Tool], tool: &str, path: &[&str]) -> Vec<String> {
    let schema = tools
        .iter()
        .find(|candidate| candidate.name == tool)
        .map(|candidate| serde_json::to_value(&candidate.input_schema).expect("schema serializes"))
        .unwrap_or_else(|| panic!("{tool} is registered"));

    fn follow_ref<'s>(
        schema: &'s serde_json::Value,
        node: &'s serde_json::Value,
    ) -> &'s serde_json::Value {
        match node.get("$ref").and_then(|value| value.as_str()) {
            Some(reference) => {
                let name = reference
                    .rsplit('/')
                    .next()
                    .expect("$ref names a definition");
                &schema["$defs"][name]
            }
            None => node,
        }
    }

    let mut node = follow_ref(&schema, &schema);
    for key in path {
        node = follow_ref(&schema, &node[*key]);
    }

    let values = node
        .get("enum")
        .or_else(|| {
            node.get("anyOf")
                .and_then(|arms| arms.as_array())
                .and_then(|arms| {
                    arms.iter()
                        .map(|arm| follow_ref(&schema, arm))
                        .find_map(|arm| arm.get("enum"))
                })
        })
        .and_then(|values| values.as_array())
        .unwrap_or_else(|| panic!("{tool} {path:?} carries no enum: {node}"));

    values
        .iter()
        .map(|value| value.as_str().expect("enum value is a string").to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tool_with_input_schema(schema: serde_json::Value) -> rmcp::model::Tool {
        let schema = schema.as_object().expect("schema object").clone();
        rmcp::model::Tool::new("nested_schema_probe", "nested schema probe", schema)
    }

    #[test]
    fn recursive_closed_schema_check_accepts_nested_closed_objects() {
        let tool = tool_with_input_schema(json!({
            "type": "object",
            "properties": {
                "outer": {
                    "type": "object",
                    "properties": {"inner": {"type": "string"}},
                    "additionalProperties": false
                }
            },
            "additionalProperties": false
        }));
        assert_closed_schemas_at_every_level(&[tool]);
    }

    #[test]
    #[should_panic(expected = "schemas that accept undeclared arguments")]
    fn recursive_closed_schema_check_rejects_a_nested_open_object() {
        let tool = tool_with_input_schema(json!({
            "type": "object",
            "properties": {
                "outer": {
                    "type": "object",
                    "properties": {"inner": {"type": "string"}}
                }
            },
            "additionalProperties": false
        }));
        assert_closed_schemas_at_every_level(&[tool]);
    }

    #[test]
    fn enum_values_follows_refs_inside_any_of_arms() {
        let tool = tool_with_input_schema(json!({
            "type": "object",
            "properties": {
                "mode": {"anyOf": [{"$ref": "#/$defs/mode"}, {"type": "null"}]}
            },
            "additionalProperties": false,
            "$defs": {"mode": {"type": "string", "enum": ["fast", "slow"]}}
        }));
        assert_eq!(
            enum_values(&[tool], "nested_schema_probe", &["properties", "mode"]),
            vec!["fast".to_string(), "slow".to_string()]
        );
    }

    #[test]
    fn closed_schema_check_honors_named_exceptions() {
        let tool = tool_with_input_schema(json!({
            "type": "object",
            "properties": {"anything": {"type": "string"}},
            "additionalProperties": true
        }));
        assert_closed_schemas(std::slice::from_ref(&tool), &["nested_schema_probe"]);
    }

    #[test]
    #[should_panic(expected = "must refuse unknown arguments")]
    fn closed_schema_check_rejects_an_open_tool() {
        let tool = tool_with_input_schema(json!({
            "type": "object",
            "properties": {"anything": {"type": "string"}},
            "additionalProperties": true
        }));
        assert_closed_schemas(&[tool], &[]);
    }
}
