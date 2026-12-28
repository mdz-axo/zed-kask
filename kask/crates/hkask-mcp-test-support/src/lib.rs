#![forbid(unsafe_code)]
//! Shared harness surface for MCP tool-behavior tests.
//!
//! Every server's `tests/tool_behavior.rs` drives its tools through the
//! `Parameters<T>` seam and parses the MCP tool-response envelope. This crate
//! carries that one shape so the per-server test files stop repeating it:
//! envelope parsing, the `invoke_tool!` macro that drives a tool and returns
//! its parsed envelope, typed contract oracles and the `contract_tests!`
//! case-table macro, shared test doubles that several servers' end-to-end
//! tests hand-rolled, and schema-pin assertions.
//!
//! The crate is test-only by usage: it is consumed through dev-dependencies,
//! so it never enters a production build. The per-server request types stay
//! in the server crates (the seam is the server's public tool method, and
//! the request construction is the test's specification).

pub use rmcp::handler::server::wrapper::Parameters;

/// Parse a tool response envelope into its JSON body.
pub fn parse_envelope(output: &str) -> serde_json::Value {
    hkask_types::tool_response::parse_tool_response(output)
        .unwrap_or_else(|| panic!("tool output must be valid JSON, got: {output}"))
}

/// The text the editor forwards to the model for a tool description
/// (`build_request_tools` in `crates/agent/src/thread.rs`): the whole
/// description up to 200 bytes, else its first sentence within 200 bytes,
/// else a 200-byte cut ending in `"..."`.
pub fn forwarded_tool_description(description: &str) -> String {
    if description.len() <= 200 {
        return description.to_string();
    }
    let mut cutoff = 200;
    while !description.is_char_boundary(cutoff) {
        cutoff -= 1;
    }
    match description[..cutoff].find(". ") {
        Some(position) => description[..=position].to_string(),
        None => format!("{}...", &description[..cutoff]),
    }
}

/// Drive a tool through the `Parameters<T>` seam and parse its envelope.
///
/// Expands to the tool call, an `.expect` naming the tool, and envelope
/// parsing — the shape every tool-behavior test repeats. Error-path tests
/// keep their own `expect_err` calls or use `contract_tests!`.
#[macro_export]
macro_rules! invoke_tool {
    ($server:expr, $method:ident, $request:expr) => {{
        let response = $server
            .$method($crate::Parameters($request))
            .await
            .expect(concat!("tool ", stringify!($method), " succeeds"));
        $crate::parse_envelope(&response)
    }};
}

pub mod break_gate;
pub mod contract;
pub mod protocol_era;
pub mod reach;
pub mod swarm;

pub mod fixtures {
    pub mod noop_inference_port;
}

pub mod schema;

pub use contract::{Expectation, check_tool_output, check_tool_result};

/// Generate one isolated `#[tokio::test]` per MCP contract case.
///
/// The case table is the test's specification: each case names the tool, the
/// call through its public `Parameters<T>` seam, and the expected channel.
/// Every case becomes its own test function, so a failure in one case does
/// not suppress the others (nextest also runs each test in its own process).
///
/// ```ignore
/// use hkask_mcp_test_support::contract_tests;
/// use hkask_types::McpErrorKind;
///
/// contract_tests! {
///     server = make_server;
///     case propose_succeeds {
///         tool: "experiment_propose",
///         call: move |server| async move {
///             server.experiment_propose(Parameters(proposal("skill"))).await
///         },
///         expect: success("/experiment/id"),
///     }
///     case seal_requires_baseline {
///         tool: "experiment_seal",
///         call: move |server| async move {
///             server.experiment_seal(Parameters(ExperimentSealRequest {
///                 experiment_id: "missing".into(),
///                 baseline_variant_id: "missing".into(),
///                 baseline_pass_rate: Some(0.5),
///                 scientific_headroom: None,
///             })).await
///         },
///         expect: error(McpErrorKind::NotFound, contains: "experiment"),
///     }
/// }
/// ```
#[macro_export]
macro_rules! contract_tests {
    (server = $server:path; $($rest:tt)*) => {
        $crate::contract_tests!(@parse server = $server; $($rest)*);
    };
    (@parse server = $server:path;) => {};
    (@parse server = $server:path;
        case $name:ident {
            tool: $tool:literal,
            call: $call:expr,
            expect: success($pointer:literal),
        }
        $($rest:tt)*
    ) => {
        $crate::contract_tests!(@emit_success
            server = $server;
            name = $name;
            tool = $tool;
            call = $call;
            pointer = $pointer
        );
        $crate::contract_tests!(@parse server = $server; $($rest)*);
    };
    (@parse server = $server:path;
        case $name:ident {
            tool: $tool:literal,
            call: $call:expr,
            expect: error($kind:expr $(, contains: $needle:expr)?),
        }
        $($rest:tt)*
    ) => {
        $crate::contract_tests!(@emit_error
            server = $server;
            name = $name;
            tool = $tool;
            call = $call;
            kind = $kind;
            needle = $crate::contract_tests!(@needle $($needle)?)
        );
        $crate::contract_tests!(@parse server = $server; $($rest)*);
    };
    (@needle) => {
        ::core::option::Option::None
    };
    (@needle $needle:expr) => {
        ::core::option::Option::Some($needle)
    };
    (@emit_success
        server = $server:path;
        name = $name:ident;
        tool = $tool:literal;
        call = $call:expr;
        pointer = $pointer:literal
    ) => {
        #[::tokio::test]
        async fn $name() {
            let server = $server();
            let result = $crate::contract::run_case(server, $call).await;
            let _body = $crate::contract::check_tool_result(
                stringify!($name),
                $tool,
                &$crate::contract::Expectation::Success { pointer: $pointer },
                result,
            );
        }
    };
    (@emit_error
        server = $server:path;
        name = $name:ident;
        tool = $tool:literal;
        call = $call:expr;
        kind = $kind:expr;
        needle = $needle:expr
    ) => {
        #[::tokio::test]
        async fn $name() {
            let server = $server();
            let result = $crate::contract::run_case(server, $call).await;
            let _ = $crate::contract::check_tool_result(
                stringify!($name),
                $tool,
                &$crate::contract::Expectation::Failure {
                    kind: $kind,
                    message_contains: $needle,
                },
                result,
            );
        }
    };
    }
