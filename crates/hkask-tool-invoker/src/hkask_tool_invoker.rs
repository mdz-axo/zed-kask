#![forbid(unsafe_code)]
//! Governed widget→MCP dispatch, in a leaf crate.
//!
//! This crate holds two things:
//!
//! 1. The [`ToolInvoker`] trait + its process-global accessor
//!    ([`set_tool_invoker`] / [`shared_tool_invoker`]). The production impl
//!    (`PanelToolInvoker`) lives in `crates/zed/src/main.rs` and delegates to
//!    `McpRuntime` (which implements `ToolPort`), so every call flows through
//!    the same metered, call-capped path as agent-initiated tool
//!    calls. Relocating the trait to a leaf crate lets the kask GPUI widget
//!    crates dispatch MCP tools without depending on a heavy panel
//!    crate (which would invert sane layering: leaf widgets → heavy panel).
//!
//!    The `McpRuntime`/`ToolPort` implementation machinery stays in
//!    `crates/zed/src/main.rs` (it needs `hkask-mcp`);
//!    only the trait + the global accessor live here.
//!
//! 2. [`BlockProvenance`] — the payload a rendered widget block carries so the
//!    widget can re-issue the *originating* MCP tool with modified args. Without
//!    it, a widget can display an artifact but cannot iterate on it; the user
//!    must re-ask the agent. Provenance is `#[serde(default)]` and additive on
//!    each block body, so existing tolerant parsers are unaffected. The
//!    serializable type itself lives in `hkask_types::block_provenance`
//!    (moved out of this GPUI-dependent crate so MCP-side block construction
//!    stays GPUI-free); consumers import it from `hkask_types` directly.
//!
//! 3. The reask correlator (widget-render measurement tap) lives in
//!    `hkask_types::render_probe` since 2026-12 — a widget crate can record a
//!    render without linking this dispatch crate.
//!
//! ## Why a leaf crate
//!
//! `hkask-viz-core` depends one-way on the widget crates
//! (`hkask-viz-core/Cargo.toml`). Widget crates do not depend on `viz-core`.
//! A widget that wants to dispatch therefore cannot reach `ToolInvoker` via
//! `viz-core`, and depending on a panel crate would pull `agent`, `editor`,
//! `project`, … into a leaf widget. This crate is the minimal shared seam: it
//! depends only on `gpui` (`Task`), `hkask-types` (`McpErrorKind` — the typed
//! error classification panels match on structurally) and `serde_json`.

use std::sync::Arc;

use gpui::Task;
use serde_json::Value;

/// Why a UI-initiated tool call failed, at the granularity a panel needs to
/// decide what to do next.
///
/// The seam previously carried a bare `String`, which forced every panel to
/// either treat all failures as terminal or substring-match the message. Both
/// were wrong in the same direction: a transient MCP transport loss (server
/// restarting after a settings change, child process replaced) was rendered as a
/// permanent error, and the panel never re-fetched. Classifying here lets a panel
/// retry exactly the failures a retry can fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvokeError {
    /// No invoker is wired yet (pre-login, or MCP servers disabled). Not a
    /// failure of the request — the dispatch path does not exist yet.
    NotWired,
    /// The server could not be reached and the request provably never left:
    /// no live connection, or it could not be re-started. Retrying is safe.
    Unavailable(String),
    /// The request was delivered and the connection dropped before a response
    /// arrived. **The operation may or may not have taken effect.**
    ///
    /// Never retried automatically — doing so could duplicate a side effect
    /// (two tasks created, a hire charged twice). A panel should refresh its
    /// view so the operator can see the true state and decide.
    Interrupted(String),
    /// The call reached the tool and failed there, or was refused before
    /// dispatch (call cap, unknown tool). Retrying repeats the same outcome.
    ///
    /// `kind` is the tool's typed classification when the failure came from
    /// the tool (SP-03: the typed kind crosses the seam — panels match
    /// structurally instead of sniffing message text); `None` for
    /// pre-dispatch refusals and transport-level failures.
    Failed {
        message: String,
        kind: Option<hkask_types::McpErrorKind>,
    },
}

impl InvokeError {
    /// Whether re-issuing the identical call is both plausibly useful and free
    /// of duplicate-side-effect risk.
    ///
    /// [`InvokeError::NotWired`] is retryable because wiring happens
    /// asynchronously at startup: a panel constructed before the deferred
    /// post-login task runs will find an invoker moments later.
    /// [`InvokeError::Interrupted`] is excluded — its outcome is unknown.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        matches!(self, InvokeError::NotWired | InvokeError::Unavailable(_))
    }

    /// Whether the operation's outcome is unknown, so the caller must re-read
    /// state rather than assume success or failure.
    #[must_use]
    pub fn is_outcome_unknown(&self) -> bool {
        matches!(self, InvokeError::Interrupted(_))
    }

    /// The operator-facing message.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            InvokeError::NotWired => NOT_WIRED_MESSAGE.to_string(),
            InvokeError::Unavailable(detail) | InvokeError::Interrupted(detail) => detail.clone(),
            InvokeError::Failed { message, .. } => message.clone(),
        }
    }
}

/// The message shown when no invoker is wired. Shared so every panel explains
/// the same condition the same way.
pub const NOT_WIRED_MESSAGE: &str = "The kask MCP servers are not connected yet. If this persists, ensure they are enabled \
     (kask.mcp.load_default).";

impl std::fmt::Display for InvokeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

/// Invoke MCP tools directly from UI surfaces (panels, widgets), bypassing the
/// agent conversation loop. The implementation (in `main.rs` as
/// `PanelToolInvoker`) delegates to `McpRuntime` (which implements `ToolPort`),
/// so every call flows through the same governed, gas-budgeted path as
/// agent-initiated tool calls.
pub trait ToolInvoker: Send + Sync {
    /// Invoke a tool on a specific MCP server. Returns the result as JSON text.
    fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        args: Value,
    ) -> Task<Result<String, InvokeError>>;
}

static TOOL_INVOKER: std::sync::Mutex<Option<Arc<dyn ToolInvoker>>> = std::sync::Mutex::new(None);

/// Inject the global tool invoker (composition root).
///
/// Called from `main.rs` after the deferred task resolves the bridge ports.
/// Re-settable — later calls replace the earlier invoker.
pub fn set_tool_invoker(invoker: Option<Arc<dyn ToolInvoker>>) {
    *TOOL_INVOKER.lock().expect("TOOL_INVOKER poisoned") = invoker;
}

/// Access the global tool invoker.
///
/// Returns `None` when the invoker has not been wired (e.g. before the deferred
/// post-login task runs, or when the MCP runtime is unavailable). Callers MUST
/// surface this as a visible error rather than silently no-op'ing — see the
/// `.rules` "Process-global hooks set at runtime need a startup-failure signal"
/// trap.
pub fn shared_tool_invoker() -> Option<Arc<dyn ToolInvoker>> {
    TOOL_INVOKER.lock().expect("TOOL_INVOKER poisoned").clone()
}

#[cfg(any(test, feature = "test-support"))]
static SCOPED_INVOKER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
static SERIAL_INVOKER_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

// `ScopedToolInvoker` cannot serialize a read made after its guard drops.
// Unit tests that assert the restored global hold this outer lock across the
// drop, while the scoped guard serializes the mutation itself.
#[cfg(test)]
fn serial_invoker_test() -> std::sync::MutexGuard<'static, ()> {
    SERIAL_INVOKER_TEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// RAII guard that serializes process-global [`ToolInvoker`] overrides and
/// restores the previous invoker on drop (including panic unwind).
#[cfg(any(test, feature = "test-support"))]
#[must_use = "dropping the guard immediately restores the previous tool invoker"]
pub struct ScopedToolInvoker {
    previous: Option<Arc<dyn ToolInvoker>>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(any(test, feature = "test-support"))]
impl ScopedToolInvoker {
    /// Acquire the global override lock, install `invoker` (or `None`), and
    /// restore the prior invoker when dropped.
    pub fn install(invoker: Option<Arc<dyn ToolInvoker>>) -> Self {
        let lock = SCOPED_INVOKER_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let previous = shared_tool_invoker();
        set_tool_invoker(invoker);
        Self {
            previous,
            _lock: lock,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for ScopedToolInvoker {
    fn drop(&mut self) {
        set_tool_invoker(self.previous.take());
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    //! Shared fakes and per-channel oracles for panel/widget tool-dispatch
    //! tests.
    //!
    //! The fake records every call and answers from one of three sources:
    //! queued results, caller-controlled GPUI tasks, or a responder closure.
    //! That covers the three shapes the panel suites previously hand-rolled
    //! (a response fake, a result queue, and a task queue) while leaving
    //! behavior-specific assertions in the tests. `ScopedToolInvoker` remains
    //! the isolation mechanism: installing a fake serializes global overrides
    //! and restores the previous invoker on drop.

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use gpui::{BackgroundExecutor, Task};
    use hkask_types::McpErrorKind;
    use serde_json::Value;

    use crate::{InvokeError, ScopedToolInvoker, ToolInvoker};

    /// One recorded dispatch through the fake.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RecordedCall {
        pub server: String,
        pub tool: String,
        pub args: Value,
    }

    enum Responses {
        Queue(VecDeque<Result<String, InvokeError>>),
        Tasks(VecDeque<Task<Result<String, InvokeError>>>),
        Responder(Box<dyn FnMut(&RecordedCall) -> Result<String, InvokeError> + Send>),
    }

    /// A recording `ToolInvoker` for panel and widget tests.
    ///
    /// Clones share the recorded calls and the response source, so a test can
    /// keep inspecting the fake after `install()` moves it into the global
    /// slot.
    #[derive(Clone)]
    pub struct FakeToolInvoker {
        calls: Arc<Mutex<Vec<RecordedCall>>>,
        responses: Arc<Mutex<Responses>>,
    }

    impl FakeToolInvoker {
        /// Answer calls from a queue of results, in order.
        pub fn with_responses(
            responses: impl IntoIterator<Item = Result<String, InvokeError>>,
        ) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                responses: Arc::new(Mutex::new(Responses::Queue(
                    responses.into_iter().collect(),
                ))),
            }
        }

        /// Answer calls from a queue of caller-controlled tasks, in order.
        ///
        /// The task does not have to be resolved yet: a test can hold its
        /// completion and settle responses out of order to exercise
        /// stale-response handling.
        pub fn with_tasks(tasks: Vec<Task<Result<String, InvokeError>>>) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                responses: Arc::new(Mutex::new(Responses::Tasks(tasks.into()))),
            }
        }

        /// Answer calls from `responder`, which sees the recorded call.
        pub fn with_responder(
            responder: impl FnMut(&RecordedCall) -> Result<String, InvokeError> + Send + 'static,
        ) -> Self {
            Self {
                calls: Arc::new(Mutex::new(Vec::new())),
                responses: Arc::new(Mutex::new(Responses::Responder(Box::new(responder)))),
            }
        }

        /// A snapshot of every call the fake has received.
        #[must_use]
        pub fn calls(&self) -> Vec<RecordedCall> {
            self.calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }

        /// Install this fake in the process-global invoker slot.
        #[must_use = "dropping the guard immediately restores the previous invoker"]
        pub fn install(self) -> ScopedToolInvoker {
            ScopedToolInvoker::install(Some(Arc::new(self)))
        }
    }

    impl ToolInvoker for FakeToolInvoker {
        fn invoke_tool(
            &self,
            server: &str,
            tool: &str,
            args: Value,
        ) -> Task<Result<String, InvokeError>> {
            let call = RecordedCall {
                server: server.to_string(),
                tool: tool.to_string(),
                args,
            };
            self.calls
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(call.clone());
            let mut responses = self
                .responses
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match &mut *responses {
                Responses::Queue(queue) => Task::ready(queue.pop_front().unwrap_or_else(|| {
                    panic!(
                        "FakeToolInvoker has no queued result for `{}` on `{server}`",
                        call.tool
                    )
                })),
                Responses::Tasks(queue) => queue.pop_front().unwrap_or_else(|| {
                    panic!(
                        "FakeToolInvoker has no queued task for `{}` on `{server}`",
                        call.tool
                    )
                }),
                Responses::Responder(responder) => Task::ready(responder(&call)),
            }
        }
    }

    /// Install a task-queue fake whose responses the test settles explicitly,
    /// in the order it chooses (including out of order). Returns the senders
    /// and the RAII invoker guard.
    pub fn install_task_queue(
        executor: &BackgroundExecutor,
        count: usize,
    ) -> (
        Vec<futures::channel::mpsc::UnboundedSender<Result<String, InvokeError>>>,
        ScopedToolInvoker,
    ) {
        let mut senders = Vec::with_capacity(count);
        let mut tasks = Vec::with_capacity(count);
        for index in 0..count {
            let (tx, mut rx) = futures::channel::mpsc::unbounded();
            tasks.push(executor.spawn(async move {
                use futures::StreamExt;
                rx.next()
                    .await
                    .unwrap_or_else(|| panic!("task sender {index} dropped"))
            }));
            senders.push(tx);
        }
        (senders, FakeToolInvoker::with_tasks(tasks).install())
    }

    /// Expected outcome at the `ToolInvoker` seam. `InvokeError::Failed`
    /// carries the tool's typed kind when the tool produced it; transport and
    /// pre-dispatch failures do not.
    #[derive(Debug, Clone, Copy)]
    pub enum InvokeExpectation {
        Success {
            pointer: &'static str,
        },
        Failure {
            kind: McpErrorKind,
            message_contains: Option<&'static str>,
        },
    }

    /// Assert a `ToolInvoker` result and return the unwrapped success body.
    ///
    /// This is the `InvokeError` channel, distinct from the direct
    /// `McpToolError` channel and from raw `{"error", "kind"}` output
    /// strings. A `Failed` with `kind: None` never satisfies a typed-kind
    /// expectation — that distinction is what the bridge and panel contracts
    /// must preserve.
    #[must_use = "the success body carries postcondition state"]
    pub fn check_invoke_result(
        case: &str,
        tool: &str,
        expectation: &InvokeExpectation,
        result: Result<String, InvokeError>,
    ) -> Value {
        match expectation {
            InvokeExpectation::Success { pointer } => match result {
                Ok(output) => {
                    let value: Value = serde_json::from_str(&output).unwrap_or_else(|error| {
                        panic!(
                            "invoke case `{case}` (tool `{tool}`): success output must be \
                             JSON: {error}: {output}"
                        )
                    });
                    if let Some(error) = hkask_types::tool_response::parse_tool_error_value(&value)
                    {
                        panic!(
                            "invoke case `{case}` (tool `{tool}`): expected success at \
                             `{pointer}`, got `{:?}` error: {}",
                            error.kind, error.message
                        );
                    }
                    let has_error_envelope = value.as_object().is_some_and(|object| {
                        object.contains_key("error") && object.contains_key("kind")
                    });
                    if has_error_envelope {
                        panic!(
                            "invoke case `{case}` (tool `{tool}`): expected success at \
                             `{pointer}`, got an unrecognized error envelope: {output}"
                        );
                    }
                    let body = hkask_types::tool_response::unwrap_tool_envelope(value);
                    body.pointer(pointer)
                        .unwrap_or_else(|| {
                            panic!(
                                "invoke case `{case}` (tool `{tool}`): success body has \
                                 no value at `{pointer}`: {body}"
                            )
                        })
                        .clone()
                }
                Err(error) => panic!(
                    "invoke case `{case}` (tool `{tool}`): expected success at \
                     `{pointer}`, got {error:?}"
                ),
            },
            InvokeExpectation::Failure {
                kind,
                message_contains,
            } => match result {
                Ok(output) => panic!(
                    "invoke case `{case}` (tool `{tool}`): expected `{kind}` failure, \
                     got success: {output}"
                ),
                Err(InvokeError::Failed {
                    message,
                    kind: actual,
                }) => {
                    assert_eq!(
                        actual,
                        Some(*kind),
                        "invoke case `{case}` (tool `{tool}`): expected tool failure \
                         `{kind}`, got {actual:?}: {message}"
                    );
                    if let Some(needle) = message_contains {
                        assert!(
                            message.contains(needle),
                            "invoke case `{case}` (tool `{tool}`): `{kind}` message must \
                             contain {needle:?}, got {message:?}"
                        );
                    }
                    Value::Null
                }
                Err(other) => panic!(
                    "invoke case `{case}` (tool `{tool}`): expected tool failure \
                     `{kind}`, got {other:?}"
                ),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_types::McpErrorKind;
    use serde_json::Value;

    fn failed_error(kind: Option<McpErrorKind>) -> InvokeError {
        InvokeError::Failed {
            message: "tool failed".to_string(),
            kind,
        }
    }

    #[test]
    fn retryable_covers_only_not_wired_and_unavailable() {
        assert!(InvokeError::NotWired.is_retryable());
        assert!(InvokeError::Unavailable("server restarting".into()).is_retryable());
        assert!(!InvokeError::Interrupted("connection dropped".into()).is_retryable());
        assert!(!failed_error(None).is_retryable());
        assert!(!failed_error(Some(McpErrorKind::Unavailable)).is_retryable());
    }

    #[test]
    fn tool_kind_retryability_does_not_leak_into_the_dispatch_taxonomy() {
        // `McpErrorKind::Unavailable` is retryable at the tool boundary, but a
        // `Failed` means the call already reached the tool: re-issuing it
        // repeats the same outcome, so the dispatch seam must not retry.
        assert!(McpErrorKind::Unavailable.is_retryable());
        assert!(!failed_error(Some(McpErrorKind::Unavailable)).is_retryable());
    }

    #[test]
    fn outcome_unknown_is_only_interrupted() {
        assert!(InvokeError::Interrupted("connection dropped".into()).is_outcome_unknown());
        assert!(!InvokeError::NotWired.is_outcome_unknown());
        assert!(!InvokeError::Unavailable("server restarting".into()).is_outcome_unknown());
        assert!(!failed_error(Some(McpErrorKind::Timeout)).is_outcome_unknown());
    }

    #[test]
    fn message_uses_the_shared_not_wired_text() {
        assert_eq!(InvokeError::NotWired.message(), NOT_WIRED_MESSAGE);
        assert_eq!(InvokeError::NotWired.to_string(), NOT_WIRED_MESSAGE);
    }

    #[test]
    fn message_returns_transport_and_tool_payloads_verbatim() {
        assert_eq!(
            InvokeError::Unavailable("server restarting".into()).message(),
            "server restarting"
        );
        assert_eq!(
            InvokeError::Interrupted("connection dropped".into()).message(),
            "connection dropped"
        );
        let failed = failed_error(Some(McpErrorKind::PermissionDenied));
        assert_eq!(failed.message(), "tool failed");
        assert_eq!(failed.to_string(), "tool failed");
    }

    #[test]
    fn failed_preserves_the_typed_kind_across_the_seam() {
        let failed = failed_error(Some(McpErrorKind::RateLimited));
        let InvokeError::Failed { kind, .. } = &failed else {
            panic!("constructed Failed variant");
        };
        assert_eq!(*kind, Some(McpErrorKind::RateLimited));
        assert_eq!(failed.clone(), failed);

        // Pre-dispatch refusals carry no tool classification.
        assert_eq!(
            failed_error(None),
            InvokeError::Failed {
                message: "tool failed".to_string(),
                kind: None,
            }
        );
    }

    struct DummyInvoker;
    impl ToolInvoker for DummyInvoker {
        fn invoke_tool(
            &self,
            _server: &str,
            _tool: &str,
            _args: Value,
        ) -> Task<Result<String, InvokeError>> {
            Task::ready(Ok("ok".to_string()))
        }
    }

    #[test]
    fn scoped_tool_invoker_restores_previous_on_drop() {
        let _serial = serial_invoker_test();
        let _outer = ScopedToolInvoker::install(None);
        assert!(shared_tool_invoker().is_none());
        set_tool_invoker(Some(Arc::new(DummyInvoker)));
        assert!(shared_tool_invoker().is_some());
        drop(_outer);
        assert!(shared_tool_invoker().is_none());
    }

    struct StubInvoker;

    impl ToolInvoker for StubInvoker {
        fn invoke_tool(
            &self,
            _server: &str,
            _tool: &str,
            _args: Value,
        ) -> Task<Result<String, InvokeError>> {
            Task::ready(Ok("{}".to_string()))
        }
    }

    #[test]
    fn global_invoker_is_unwired_until_set_and_replaceable() {
        let _serial = serial_invoker_test();
        // Hold the override lock for the whole test: sibling tests install
        // process-global fakes through `ScopedToolInvoker`.
        let _guard = ScopedToolInvoker::install(None);
        assert!(shared_tool_invoker().is_none());

        set_tool_invoker(Some(Arc::new(StubInvoker)));
        assert!(shared_tool_invoker().is_some());

        // Composition root re-wiring replaces the earlier invoker.
        set_tool_invoker(Some(Arc::new(StubInvoker)));
        assert!(shared_tool_invoker().is_some());

        set_tool_invoker(None);
        assert!(shared_tool_invoker().is_none());
    }
}

#[cfg(test)]
mod test_support_tests {
    use super::*;
    use crate::test_support::{
        FakeToolInvoker, InvokeExpectation, RecordedCall, check_invoke_result,
    };
    use hkask_types::McpErrorKind;

    #[test]
    fn fake_records_calls_and_answers_from_its_queue() {
        let _serial = serial_invoker_test();
        let fake = FakeToolInvoker::with_responses([
            Ok("{\"content\": {\"ok\": true}}".to_string()),
            Err(InvokeError::Unavailable("restarting".to_string())),
        ]);
        let _guard = fake.clone().install();
        let invoker = shared_tool_invoker().expect("fake installed");
        let first = invoker.invoke_tool("srv", "tool_a", serde_json::json!({"n": 1}));
        let second = invoker.invoke_tool("srv", "tool_b", serde_json::json!({"n": 2}));
        let _ = first;
        let _ = second;
        assert_eq!(
            fake.calls(),
            vec![
                RecordedCall {
                    server: "srv".into(),
                    tool: "tool_a".into(),
                    args: serde_json::json!({"n": 1}),
                },
                RecordedCall {
                    server: "srv".into(),
                    tool: "tool_b".into(),
                    args: serde_json::json!({"n": 2}),
                },
            ]
        );
    }

    #[test]
    fn invoke_oracle_accepts_a_typed_tool_failure() {
        let body = check_invoke_result(
            "typed failure",
            "demo",
            &InvokeExpectation::Failure {
                kind: McpErrorKind::InvalidArgument,
                message_contains: Some("bad"),
            },
            Err(InvokeError::Failed {
                message: "bad request".into(),
                kind: Some(McpErrorKind::InvalidArgument),
            }),
        );
        assert_eq!(body, serde_json::Value::Null);
    }

    #[test]
    fn invoke_success_oracle_reads_a_success_response() {
        let body = check_invoke_result(
            "success",
            "demo",
            &InvokeExpectation::Success { pointer: "/ok" },
            Ok(serde_json::json!({"content": {"ok": true}}).to_string()),
        );
        assert_eq!(body, serde_json::json!(true));
    }

    #[test]
    #[should_panic(expected = "got `Some(PermissionDenied)` error")]
    fn invoke_success_oracle_rejects_a_raw_error_envelope() {
        let _ = check_invoke_result(
            "raw error",
            "demo",
            &InvokeExpectation::Success { pointer: "/ok" },
            Ok(serde_json::json!({
                "error": "missing credential",
                "kind": "permission_denied"
            })
            .to_string()),
        );
    }

    #[test]
    #[should_panic(expected = "got an unrecognized error envelope")]
    fn invoke_success_oracle_rejects_an_unknown_kind_envelope() {
        let _ = check_invoke_result(
            "future error",
            "demo",
            &InvokeExpectation::Success { pointer: "/ok" },
            Ok(serde_json::json!({
                "error": "from a future server",
                "kind": "future_kind"
            })
            .to_string()),
        );
    }

    #[test]
    #[should_panic(expected = "expected tool failure `invalid_argument`, got None")]
    fn invoke_oracle_rejects_an_erased_tool_kind() {
        let _ = check_invoke_result(
            "erased kind",
            "demo",
            &InvokeExpectation::Failure {
                kind: McpErrorKind::InvalidArgument,
                message_contains: None,
            },
            Err(InvokeError::Failed {
                message: "bad request".into(),
                kind: None,
            }),
        );
    }

    #[test]
    #[should_panic(expected = "expected tool failure `unavailable`, got Unavailable")]
    fn invoke_oracle_distinguishes_transport_from_tool_failure() {
        let _ = check_invoke_result(
            "transport outage",
            "demo",
            &InvokeExpectation::Failure {
                kind: McpErrorKind::Unavailable,
                message_contains: None,
            },
            Err(InvokeError::Unavailable("connection refused".into())),
        );
    }

    #[test]
    #[should_panic(expected = "FakeToolInvoker has no queued result for `unscripted_tool`")]
    fn exhausted_fake_queue_names_the_unscripted_tool() {
        let _serial = serial_invoker_test();
        let fake = FakeToolInvoker::with_responses([]);
        let _guard = fake.install();
        let invoker = shared_tool_invoker().expect("fake installed");
        let _ = invoker.invoke_tool("srv", "unscripted_tool", serde_json::json!({}));
    }
}
