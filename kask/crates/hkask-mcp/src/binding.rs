//! Runtime binding validation — the verification ladder's fifth rung.
//!
//! Agent-originated tool calls are validated and syntactically repaired in
//! `crates/agent/src/tool_input_validation.rs`. Panel, IPC, and child-server
//! calls enter `McpRuntime` directly and bypass that path. This module is the
//! shared strict check: the caller's arguments must satisfy the tool's
//! discovered JSON Schema before dispatch. It never repairs or invents values.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use thiserror::Error;

/// Compiled validators are immutable and a discovered server's tool schemas
/// are stable, so compile once per distinct schema. The cap is a backstop
/// against a long-lived process churning dynamic servers; the fleet's
/// declared surface is a few hundred schemas.
const MAX_CACHED_SCHEMAS: usize = 1024;

type CompiledValidator = jsonschema::Validator;

fn validator_cache() -> &'static Mutex<HashMap<String, Arc<CompiledValidator>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<CompiledValidator>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn compiled_validator(
    tool_name: &str,
    schema: &Value,
) -> Result<Arc<CompiledValidator>, BindingError> {
    let key = schema.to_string();
    let mut cache = validator_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(validator) = cache.get(&key) {
        return Ok(Arc::clone(validator));
    }
    let validator = Arc::new(jsonschema::validator_for(schema).map_err(|error| {
        BindingError::InvalidSchema {
            tool_name: tool_name.to_string(),
            detail: error.to_string(),
        }
    })?);
    if cache.len() >= MAX_CACHED_SCHEMAS {
        cache.clear();
    }
    cache.insert(key, Arc::clone(&validator));
    Ok(validator)
}

/// Why a tool call was refused at the binding rung.
#[derive(Debug, Error)]
pub(crate) enum BindingError {
    /// The tool's discovered schema could not be compiled — a configuration
    /// error, so the call fails closed.
    #[error("tool '{tool_name}' has an invalid declared input schema: {detail}")]
    InvalidSchema { tool_name: String, detail: String },
    /// The caller's arguments do not satisfy the declared schema.
    #[error("Invalid arguments for tool '{tool_name}': {detail}")]
    InvalidArguments { tool_name: String, detail: String },
}

/// Validate `args` against a tool's declared input schema.
///
/// A null schema means the tool declared no contract (test fixtures and
/// legacy metadata); there is nothing to bind. A non-null schema that cannot
/// be compiled is a configuration error and fails closed.
pub(crate) fn validate_tool_arguments(
    tool_name: &str,
    schema: &Value,
    args: &Value,
) -> Result<(), BindingError> {
    if schema.is_null() {
        return Ok(());
    }
    let validator = compiled_validator(tool_name, schema)?;
    let errors: Vec<String> = validator
        .iter_errors(args)
        .map(|error| error.to_string())
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(BindingError::InvalidArguments {
            tool_name: tool_name.to_string(),
            detail: errors.join("; "),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn schema() -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string"},
                "limit": {"type": "integer"}
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    #[test]
    fn accepts_arguments_matching_the_declared_schema() {
        let args = json!({"path": "src/main.rs", "limit": 10});
        assert!(validate_tool_arguments("read_file", &schema(), &args).is_ok());
    }

    #[test]
    fn rejects_missing_required_fields_before_dispatch() {
        let error = validate_tool_arguments("read_file", &schema(), &json!({}))
            .expect_err("missing path must be refused")
            .to_string();
        assert!(error.contains("path"), "{error}");
    }

    #[test]
    fn rejects_wrong_types_and_unknown_fields() {
        let wrong_type = json!({"path": 7});
        assert!(
            validate_tool_arguments("read_file", &schema(), &wrong_type)
                .expect_err("integer path must be refused")
                .to_string()
                .contains("string")
        );

        let unknown = json!({"path": "src/main.rs", "surprise": true});
        assert!(
            validate_tool_arguments("read_file", &schema(), &unknown)
                .expect_err("unknown field must be refused")
                .to_string()
                .contains("surprise")
        );
    }

    #[test]
    fn null_schema_is_an_explicit_no_contract_case() {
        assert!(validate_tool_arguments("fixture", &Value::Null, &json!({"x": 1})).is_ok());
    }

    #[test]
    fn malformed_schema_fails_closed() {
        let error = validate_tool_arguments("broken", &json!({"type": 7}), &json!({}))
            .expect_err("an invalid schema must not silently admit the call")
            .to_string();
        assert!(error.contains("invalid declared input schema"), "{error}");
    }

    #[test]
    fn compiled_schema_is_cached_across_calls() {
        let schema = schema();
        let first = compiled_validator("read_file", &schema).expect("valid schema");
        let second = compiled_validator("read_file", &schema).expect("valid schema");
        assert!(Arc::ptr_eq(&first, &second));
    }
}
