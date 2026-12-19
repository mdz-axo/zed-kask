//! Typed contract oracles for MCP tool-behavior tests.
//!
//! The testing standard requires every tool to be exercised through its
//! public `Parameters<T>` seam for happy path, invalid input, boundary cases,
//! and error specificity. This module supplies the *oracles*, not the cases:
//! a test still names its request, its expected success shape, and any
//! postconditions. The shared code only makes the failure diagnostics
//! consistent and prevents a success/error channel from being mistaken for
//! another.
//!
//! Three result channels exist in the tree and are deliberately kept
//! distinct:
//!
//! 1. Direct server methods return `Result<String, McpToolError>` —
//!    [`check_tool_result`].
//! 2. Panel invokers return `Result<String, InvokeError>` — the oracle lives
//!    with `hkask-tool-invoker` so the GPUI-side crate stays independent.
//! 3. A raw output string may carry the serialized `{"error", "kind"}`
//!    envelope — [`check_tool_output`].
//!
//! The `contract_tests!` macro in the crate root generates one `#[tokio::test]`
//! per case, so a table of cases keeps nextest's per-test isolation: the first
//! failure does not hide the remaining cases.

use std::future::Future;

use hkask_mcp_server::server::McpToolError;
use hkask_types::McpErrorKind;
use serde_json::Value;

/// Run one contract case's call with a typed server.
///
/// The generic bound gives the `contract_tests!` closure its parameter type,
/// which a bare `($call)(server)` cannot always infer before a method call.
pub async fn run_case<S, F, Fut>(server: S, call: F) -> Result<String, McpToolError>
where
    F: FnOnce(S) -> Fut,
    Fut: Future<Output = Result<String, McpToolError>>,
{
    call(server).await
}

/// What a contract case expects at its seam.
#[derive(Debug, Clone, Copy)]
pub enum Expectation {
    /// The tool succeeds and the unwrapped `content` contains `pointer`
    /// (an RFC 6901 JSON Pointer, e.g. `"/experiment/id"`).
    Success { pointer: &'static str },
    /// The tool returns `McpToolError` with `kind`, optionally containing
    /// `message_contains` in its message.
    Failure {
        kind: McpErrorKind,
        message_contains: Option<&'static str>,
    },
}

/// Assert a direct server-method result against `expectation` and return the
/// unwrapped success body for test-specific postconditions.
///
/// Panics name the case, tool, expected channel, and actual outcome so an
/// agent can repair the contract without re-running it blind.
#[must_use = "the success body carries postcondition state"]
pub fn check_tool_result(
    case: &str,
    tool: &str,
    expectation: &Expectation,
    result: Result<String, McpToolError>,
) -> Value {
    match expectation {
        Expectation::Success { pointer } => match result {
            Ok(output) => {
                let body = crate::parse_envelope(&output);
                assert_json_pointer(case, tool, &body, pointer);
                body
            }
            Err(error) => panic!(
                "contract case `{case}` (tool `{tool}`): expected success at `{pointer}`, \
                 got `{}` error: {}",
                error.kind, error.message
            ),
        },
        Expectation::Failure {
            kind,
            message_contains,
        } => match result {
            Ok(output) => panic!(
                "contract case `{case}` (tool `{tool}`): expected `{kind}` error, \
                 got success: {output}"
            ),
            Err(error) => {
                assert_eq!(
                    error.kind, *kind,
                    "contract case `{case}` (tool `{tool}`): expected `{kind}` error, \
                     got `{}`: {}",
                    error.kind, error.message
                );
                if let Some(needle) = message_contains {
                    assert!(
                        error.message.contains(needle),
                        "contract case `{case}` (tool `{tool}`): `{kind}` message must \
                         contain {needle:?}, got {:?}",
                        error.message
                    );
                }
                Value::Null
            }
        },
    }
}

/// Assert a raw tool-output string against `expectation`.
///
/// This is the channel used by panel-style callers that receive the
/// serialized `{"error", "kind"}` envelope in an `Ok` payload. It is not a
/// substitute for [`check_tool_result`] at the direct server seam.
#[must_use = "the success body carries postcondition state"]
pub fn check_tool_output(case: &str, tool: &str, expectation: &Expectation, output: &str) -> Value {
    let parsed = serde_json::from_str::<Value>(output);
    let error = parsed
        .as_ref()
        .ok()
        .and_then(hkask_types::tool_response::parse_tool_error_value);
    // `parse_tool_error` returns None both for an ordinary success payload and
    // for an error-shaped payload whose kind string this build does not know.
    // Distinguish them so a future server kind is not misreported as success.
    let has_error_envelope = parsed
        .as_ref()
        .ok()
        .and_then(Value::as_object)
        .is_some_and(|object| object.contains_key("error") && object.contains_key("kind"));
    match expectation {
        Expectation::Success { pointer } => {
            if let Some(error) = error {
                panic!(
                    "contract case `{case}` (tool `{tool}`): expected success at \
                     `{pointer}`, got `{}` error: {}",
                    error
                        .kind
                        .map_or_else(|| "unknown".to_string(), |kind| kind.to_string()),
                    error.message
                );
            }
            if has_error_envelope {
                panic!(
                    "contract case `{case}` (tool `{tool}`): expected success at \
                     `{pointer}`, got an unrecognized error envelope: {output}"
                );
            }
            let body = match &parsed {
                Ok(value) => hkask_types::tool_response::unwrap_tool_envelope(value.clone()),
                Err(parse_error) => {
                    panic!("tool output must be valid JSON, got: {output}: {parse_error}")
                }
            };
            assert_json_pointer(case, tool, &body, pointer);
            body
        }
        Expectation::Failure {
            kind,
            message_contains,
        } => {
            let Some(error) = error else {
                if let Err(parse_error) = &parsed {
                    panic!(
                        "contract case `{case}` (tool `{tool}`): expected `{kind}` error \
                         envelope, got malformed JSON: {parse_error}: {output}"
                    );
                }
                if has_error_envelope {
                    panic!(
                        "contract case `{case}` (tool `{tool}`): expected `{kind}` error \
                         envelope, got an unrecognized error kind: {output}"
                    );
                }
                panic!(
                    "contract case `{case}` (tool `{tool}`): expected `{kind}` error \
                     envelope, got success: {output}"
                );
            };
            assert_eq!(
                error.kind,
                Some(*kind),
                "contract case `{case}` (tool `{tool}`): expected `{kind}` error \
                 envelope, got `{:?}`: {}",
                error.kind,
                error.message
            );
            if let Some(needle) = message_contains {
                assert!(
                    error.message.contains(needle),
                    "contract case `{case}` (tool `{tool}`): `{kind}` message must \
                     contain {needle:?}, got {:?}",
                    error.message
                );
            }
            Value::Null
        }
    }
}

/// Return the value at an RFC 6901 JSON Pointer, with a contract-shaped panic.
pub fn assert_json_pointer<'a>(
    case: &str,
    tool: &str,
    body: &'a Value,
    pointer: &str,
) -> &'a Value {
    body.pointer(pointer).unwrap_or_else(|| {
        panic!(
            "contract case `{case}` (tool `{tool}`): success body has no value at \
             `{pointer}`: {body}"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Parameters;
    use hkask_types::McpErrorKind;
    use serde_json::json;

    fn success(body: Value) -> Result<String, McpToolError> {
        Ok(json!({ "content": body }).to_string())
    }

    struct DemoServer;

    impl DemoServer {
        async fn demo_success(
            &self,
            Parameters(_request): Parameters<Value>,
        ) -> Result<String, McpToolError> {
            success(json!({"ok": true}))
        }

        async fn demo_failure(
            &self,
            Parameters(_request): Parameters<Value>,
        ) -> Result<String, McpToolError> {
            Err(McpToolError::invalid_argument("demo is invalid"))
        }
    }

    fn make_demo() -> DemoServer {
        DemoServer
    }

    crate::contract_tests! {
        server = make_demo;
        case macro_expands_a_success_case {
            tool: "demo_success",
            call: move |server| async move {
                server.demo_success(Parameters(json!({}))).await
            },
            expect: success("/ok"),
        }
        case macro_expands_a_failure_case {
            tool: "demo_failure",
            call: move |server| async move {
                server.demo_failure(Parameters(json!({}))).await
            },
            expect: error(McpErrorKind::InvalidArgument, contains: "invalid"),
        }
    }

    #[test]
    fn success_oracle_returns_unwrapped_content_for_postconditions() {
        let body = check_tool_result(
            "happy",
            "demo",
            &Expectation::Success {
                pointer: "/items/0",
            },
            success(json!({"items": [1, 2]})),
        );
        assert_eq!(body["items"][1], 2);
    }

    #[test]
    #[should_panic(expected = "success body has no value at `/missing`")]
    fn success_oracle_rejects_a_missing_pointer() {
        let _ = check_tool_result(
            "missing",
            "demo",
            &Expectation::Success {
                pointer: "/missing",
            },
            success(json!({"items": []})),
        );
    }

    #[test]
    #[should_panic(expected = "expected `invalid_argument` error, got `internal`")]
    fn failure_oracle_rejects_the_wrong_kind() {
        let _ = check_tool_result(
            "wrong kind",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::InvalidArgument,
                message_contains: None,
            },
            Err(McpToolError::internal("boom")),
        );
    }

    #[test]
    fn failure_oracle_accepts_the_expected_kind_and_message() {
        let _ = check_tool_result(
            "expected",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::NotFound,
                message_contains: Some("missing"),
            },
            Err(McpToolError::not_found("missing board")),
        );
    }

    #[test]
    #[should_panic(expected = "expected `not_found` error envelope, got success")]
    fn output_oracle_rejects_a_success_payload() {
        let _ = check_tool_output(
            "raw",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::NotFound,
                message_contains: None,
            },
            &json!({"content": {"ok": true}}).to_string(),
        );
    }

    #[test]
    fn output_oracle_reads_the_error_envelope_channel() {
        let _ = check_tool_output(
            "raw error",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::PermissionDenied,
                message_contains: Some("credential"),
            },
            &json!({"error": "missing credential", "kind": "permission_denied"}).to_string(),
        );
    }

    #[test]
    #[should_panic(
        expected = "expected `not_found` error envelope, got an unrecognized error kind"
    )]
    fn output_oracle_does_not_misclassify_an_unknown_kind() {
        let _ = check_tool_output(
            "future kind",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::NotFound,
                message_contains: None,
            },
            &json!({"error": "from a future server", "kind": "future_kind"}).to_string(),
        );
    }

    #[test]
    #[should_panic(expected = "expected success at `/ok`, got `permission_denied` error")]
    fn output_success_oracle_rejects_an_error_envelope() {
        let _ = check_tool_output(
            "raw error under success",
            "demo",
            &Expectation::Success { pointer: "/ok" },
            &json!({"error": "missing credential", "kind": "permission_denied"}).to_string(),
        );
    }

    #[test]
    #[should_panic(expected = "expected success at `/ok`, got an unrecognized error envelope")]
    fn output_success_oracle_rejects_an_unknown_kind_envelope() {
        let _ = check_tool_output(
            "future kind under success",
            "demo",
            &Expectation::Success { pointer: "/ok" },
            &json!({"error": "from a future server", "kind": "future_kind"}).to_string(),
        );
    }

    #[test]
    #[should_panic(expected = "tool output must be valid JSON")]
    fn output_success_oracle_rejects_malformed_json() {
        let _ = check_tool_output(
            "malformed",
            "demo",
            &Expectation::Success { pointer: "/ok" },
            "not json",
        );
    }

    #[test]
    #[should_panic(expected = "got malformed JSON")]
    fn output_failure_oracle_distinguishes_malformed_json_from_success() {
        let _ = check_tool_output(
            "malformed failure",
            "demo",
            &Expectation::Failure {
                kind: McpErrorKind::NotFound,
                message_contains: None,
            },
            "not json",
        );
    }
}
