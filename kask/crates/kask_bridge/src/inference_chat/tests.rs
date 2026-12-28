use hkask_types::ChatMessage;
use hkask_types::ChatToolDefinition;
use hkask_types::ChatToolFunction;
use hkask_types::template::LLMParameters;
use hkask_types::{InferenceError, InferencePort};
use language_model_core::LanguageModelToolChoice;
use language_model_core::ProviderErrorCategory;
use language_model_core::{LanguageModelCompletionError, LanguageModelProviderName};
use std::sync::Arc;
use std::time::Duration;

/// D61-style scoping pin (the memory::ingest classifier race): a scoped
/// port on this thread is served regardless of a parallel thread writing
/// the process-global slot — the exact interference that made the
/// classifier test fail nondeterministically in the parallel suite —
/// the scoped install never touches the global, and the guard's drop
/// restores the global read on this thread.
#[test]
fn scoped_port_isolates_a_thread_from_global_slot_interference() {
    let scoped: std::sync::Arc<dyn InferencePort> =
        std::sync::Arc::new(crate::NoModelInferencePort);
    let guard = super::set_scoped_inference_port(std::sync::Arc::clone(&scoped));

    // The saboteur hammers the process-global slot from another thread.
    std::thread::spawn(|| {
        super::set_global_inference_port(std::sync::Arc::new(crate::NoModelInferencePort));
        super::clear_global_inference_port();
        super::set_global_inference_port(std::sync::Arc::new(crate::NoModelInferencePort));
    })
    .join()
    .expect("saboteur thread");

    let served = super::global_inference_port().expect("the scoped port is served");
    assert!(
        std::sync::Arc::ptr_eq(&served, &scoped),
        "the thread's scoped port wins over any process-global interference"
    );

    // The scoped install never wrote the global: another thread still
    // sees the saboteur's last write, not the scoped port.
    let other_thread = std::thread::spawn(super::global_inference_port);
    let global_seen = other_thread
        .join()
        .expect("probe thread")
        .expect("the global slot holds the saboteur's port");
    assert!(
        !std::sync::Arc::ptr_eq(&global_seen, &scoped),
        "the scoped port never leaked into the process-global slot"
    );

    drop(guard);
    let after = super::global_inference_port().expect("the global read is restored");
    assert!(
        std::sync::Arc::ptr_eq(&after, &global_seen),
        "guard drop restores the process-global read on this thread"
    );

    // Test hygiene: leave the global slot as production expects it.
    super::clear_global_inference_port();
}

fn test_resilience_config() -> crate::InferenceResilienceConfig {
    crate::InferenceResilienceConfig {
        transient_failure_threshold: 3,
        open_duration: Duration::from_secs(30),
    }
}

/// Build a `LanguageModelInferencePort` over a fresh fake provider —
/// the construction every resilience test repeats, varying only the
/// timeout, the concurrency bound, and the resilience config. Returns the
/// provider and its model too: the fake-driving tests send events through
/// the provider (`fake.send_last_*(&model, ..)`).
fn test_port(
    cx: &mut gpui::TestAppContext,
    timeout: Duration,
    max_concurrency: usize,
    resilience: crate::InferenceResilienceConfig,
) -> (
    super::LanguageModelInferencePort,
    Arc<language_model::fake_provider::FakeLanguageModelProvider>,
    language_model::LanguageModel,
    gpui::Task<()>,
) {
    // Upstream #64750 made LanguageModel plain data served by its
    // provider: completions resolve the provider through the global
    // registry (`read_global` → `provider_for_model`), so the fixture
    // must install a registry — and it must hold the same fake
    // instance the tests assert against. A bare fake (the pre-merge
    // fixture) panics with "no state of type
    // GlobalLanguageModelRegistry exists" on every completion.
    let fake = cx.update(|cx| language_model::LanguageModelRegistry::test(cx));
    let model = fake.model("fake");
    let (port, task) = super::LanguageModelInferencePort::new(
        Arc::new(model.clone()),
        timeout,
        max_concurrency,
        resilience,
        cx.to_async(),
    );
    (port, fake, model, task)
}

/// The canned `ProviderRejection` the resilience tests inject through the
/// fake — provider and wire message constant, varying in status, code,
/// and retryability class. The auth-rejection detail test keeps its own
/// construction (a different wire message).
fn provider_rejection(
    status: Option<http_client::StatusCode>,
    code: &str,
    category: ProviderErrorCategory,
) -> LanguageModelCompletionError {
    LanguageModelCompletionError::ProviderRejection {
        provider: LanguageModelProviderName::new("OpenRouter"),
        status,
        code: Some(code.to_string()),
        message: "Provider returned error".to_string(),
        retry_after: None,
        category,
    }
}

/// expect: "Inference reports include cached prompt categories and preserve provider cost" [P8]
#[test]
fn completion_usage_includes_cached_tokens() {
    let mut accumulator = super::StreamAccumulator::new("fixture".into());
    accumulator
        .process_event(Ok(
            language_model_core::LanguageModelCompletionEvent::UsageUpdate(
                language_model_core::TokenUsage {
                    input_tokens: 4,
                    output_tokens: 7,
                    cache_creation_input_tokens: 3,
                    cache_read_input_tokens: 5,
                },
            ),
        ))
        .expect("usage event");
    let result = accumulator.into_result();
    assert_eq!(result.usage.prompt_tokens, 12);
    assert_eq!(result.usage.total_tokens, 19);
    assert!(result.usage.reported);
}

#[test]
fn completion_requires_explicit_terminal_stop() {
    let mut incomplete = super::StreamAccumulator::new("test-model".to_string());
    incomplete
        .process_event(Ok(language_model_core::LanguageModelCompletionEvent::Text(
            "partial JSON".to_string(),
        )))
        .expect("text event");
    assert!(matches!(
        incomplete.ensure_terminal_stop(),
        Err(InferenceError::Connection(_))
    ));
    assert_eq!(incomplete.into_result().finish_reason, "missing_stop");

    let mut complete = super::StreamAccumulator::new("test-model".to_string());
    complete
        .process_event(Ok(language_model_core::LanguageModelCompletionEvent::Stop(
            language_model_core::StopReason::EndTurn,
        )))
        .expect("terminal stop event");
    complete
        .ensure_terminal_stop()
        .expect("explicit terminal stop");
    assert_eq!(complete.into_result().finish_reason, "stop");
}

#[test]
fn tool_call_truncation_maps_to_non_transient_generation_error() {
    // Mirrors D36 (see DIVERGENCE.md): a generation stream cut mid-tool-call reaches
    // MCP-server inference as a Generation error whose detail names the
    // tool and the cut, with no "classification: transient" marker —
    // matching the zed-side non-retryable classification.
    let error = LanguageModelCompletionError::ToolCallTruncated {
        tool_name: "corpus_query".to_string(),
        json_parse_error: "EOF while parsing a value at line 1 column 9".to_string(),
        raw_input_chars: 9,
    };
    let inference_error = super::inference_error_from_completion(error);
    let InferenceError::Generation(detail) = &inference_error else {
        panic!("truncation must map to a Generation error");
    };
    assert!(detail.contains("corpus_query"));
    assert!(detail.contains("truncated mid-JSON"));
    assert!(!detail.contains("classification: transient"));
    assert!(!super::is_transient_inference_failure(&inference_error));
}

// ── Provider-rejection detail preservation (D43-adjacent, bridge path) ──

#[test]
fn completion_error_detail_carries_rejection_wire_fields() {
    // The 2026-09-10 incident class: without enrichment, a rejection's
    // Display is the wire message only — 402/429/502/statusless all read
    // "Provider returned error". The detail must carry every preserved
    // wire field plus the retryability class.
    let rejection = provider_rejection(
        Some(http_client::StatusCode::BAD_GATEWAY),
        "502",
        ProviderErrorCategory::InternalServer,
    );
    let detail = super::completion_error_detail(&rejection);
    assert!(detail.contains("OpenRouter"));
    assert!(detail.contains("502"));
    assert!(detail.contains("InternalServer"));
    assert!(detail.contains("transient"));
    assert!(detail.contains("Provider returned error"));
}

#[test]
fn completion_error_detail_marks_statusless_rejections_permanent() {
    // Mid-stream rejections carry no HTTP status; a code mapping to no
    // known category is permanent-class — the sub-second failure
    // signature from the incident log.
    let rejection = provider_rejection(None, "499", ProviderErrorCategory::Other);
    let detail = super::completion_error_detail(&rejection);
    assert!(detail.contains("none (mid-stream rejection)"));
    assert!(detail.contains("499"));
    assert!(detail.contains("Other"));
    assert!(detail.contains("permanent"));
}

#[test]
fn completion_auth_rejection_maps_to_typed_auth_error() {
    let rejection = LanguageModelCompletionError::ProviderRejection {
        provider: LanguageModelProviderName::new("OpenRouter"),
        status: Some(http_client::StatusCode::UNAUTHORIZED),
        code: Some("401".to_string()),
        message: "invalid credential".to_string(),
        retry_after: None,
        category: ProviderErrorCategory::Authentication,
    };
    assert!(matches!(
        super::inference_error_from_completion(rejection),
        InferenceError::Auth(_)
    ));
}

/// expect: "Permanent completion failures preserve the operator action they require"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: completion fails through configuration, model, or non-retryable provider paths
/// post: each path maps to its distinct permanent-failure category
#[test]
fn permanent_completion_errors_preserve_typed_categories() {
    let configuration = super::inference_error_from_completion(
        LanguageModelCompletionError::DataRetentionConsentRequired {
            model_name: "retained-model".to_string(),
        },
    );
    assert!(matches!(configuration, InferenceError::NotConfigured(_)));
    assert_eq!(
        super::permanent_inference_failure(&configuration).map(|(kind, _)| kind),
        Some(hkask_regulation::InferencePermanentFailureKind::Configuration)
    );

    let model =
        super::inference_error_from_completion(LanguageModelCompletionError::ProviderRejection {
            provider: LanguageModelProviderName::new("OpenRouter"),
            status: Some(http_client::StatusCode::NOT_FOUND),
            code: Some("404".to_string()),
            message: "model not found".to_string(),
            retry_after: None,
            category: ProviderErrorCategory::EndpointNotFound,
        });
    assert!(matches!(model, InferenceError::Model(_)));
    assert_eq!(
        super::permanent_inference_failure(&model).map(|(kind, _)| kind),
        Some(hkask_regulation::InferencePermanentFailureKind::Model)
    );

    let provider = super::inference_error_from_completion(LanguageModelCompletionError::Other(
        anyhow::anyhow!("permanent provider failure"),
    ));
    assert!(matches!(provider, InferenceError::Generation(_)));
    assert_eq!(
        super::permanent_inference_failure(&provider).map(|(kind, _)| kind),
        Some(hkask_regulation::InferencePermanentFailureKind::Provider)
    );
}

/// expect: "A missing provider credential remains an authorization failure and never quarantines inference"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: three sequential provider streams fail because their API key is absent
/// post: the circuit remains closed and all three failures are observable as authorization receipts
#[gpui::test]
async fn missing_api_key_failures_do_not_open_the_transient_circuit(cx: &mut gpui::TestAppContext) {
    let (port, fake, model, _task) =
        test_port(cx, Duration::from_secs(300), 1, test_resilience_config());

    for attempt_index in 0..3 {
        let attempt_port = port.clone();
        let prompt = format!("missing-key-{attempt_index}");
        let attempt = cx.spawn(async move |_cx| {
            attempt_port
                .generate(&prompt, &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        fake.send_last_error(
            &model,
            LanguageModelCompletionError::NoApiKey {
                provider: LanguageModelProviderName::new("OpenRouter"),
            },
        );
        cx.run_until_parked();
        assert!(matches!(attempt.await, Err(InferenceError::Auth(_))));
    }

    let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
        .await
        .expect("in-process resilience observation");
    assert_eq!(
        observation.snapshot.circuit_state,
        hkask_regulation::InferenceCircuitState::Closed
    );
    assert_eq!(observation.permanent_failures.len(), 3);
    assert!(observation.permanent_failures.iter().all(|receipt| {
        receipt.kind == hkask_regulation::InferencePermanentFailureKind::Authorization
    }));
}

/// expect: "An unobserved inference receipt backlog is bounded and names the lost interval"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: 260 permanent failures and one circuit transition occur while the cursor stays at zero
/// post: 256 events remain observable, gap names 1..=5, and the next cursor acknowledges the rest
#[gpui::test]
async fn inference_observation_overflow_is_bounded_and_names_lost_ids(
    cx: &mut gpui::TestAppContext,
) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(300), 1, test_resilience_config());

    for index in 0..260u64 {
        let permit = port
            .resilience
            .admit()
            .expect("closed circuit admits observation setup");
        permit.complete(
            false,
            false,
            Some((
                hkask_regulation::InferencePermanentFailureKind::Provider,
                format!("failure {index}"),
            )),
        );
    }
    for _ in 0..test_resilience_config().transient_failure_threshold {
        let permit = port
            .resilience
            .admit()
            .expect("closed circuit admits transition setup");
        permit.complete(false, true, None);
    }

    let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
        .await
        .expect("in-process resilience observation");

    assert_eq!(
        observation.gap,
        Some(hkask_regulation::InferenceObservationGap {
            first_lost_id: 1,
            last_lost_id: 5,
        })
    );
    assert_eq!(observation.permanent_failures.len(), 255);
    assert_eq!(
        observation
            .permanent_failures
            .first()
            .map(|receipt| receipt.id),
        Some(6)
    );
    assert_eq!(
        observation
            .permanent_failures
            .last()
            .map(|receipt| receipt.id),
        Some(260)
    );
    assert_eq!(observation.interventions.len(), 1);
    assert_eq!(
        observation.interventions.first().map(|receipt| receipt.id),
        Some(261)
    );
    assert_eq!(observation.next_cursor, 261);

    let partial = hkask_regulation::InferenceResilienceSource::observe_since(&port, 3)
        .await
        .expect("partial-cursor observation");
    assert_eq!(
        partial.gap,
        Some(hkask_regulation::InferenceObservationGap {
            first_lost_id: 4,
            last_lost_id: 5,
        }),
        "only the unacknowledged part of the interval is reported"
    );

    let retried = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
        .await
        .expect("retry from the same cursor");
    assert_eq!(
        retried.gap, observation.gap,
        "an unacknowledged overflow remains reportable"
    );
    assert_eq!(retried.permanent_failures.len(), 255);
    assert_eq!(retried.interventions.len(), 1);

    let acknowledged = hkask_regulation::InferenceResilienceSource::observe_since(&port, 261)
        .await
        .expect("acknowledged observation");
    assert_eq!(acknowledged.gap, None);
    assert!(acknowledged.permanent_failures.is_empty());
    assert!(acknowledged.interventions.is_empty());
    assert_eq!(acknowledged.next_cursor, 261);
}

#[test]
fn completion_error_detail_passes_non_rejections_through() {
    let transport = LanguageModelCompletionError::Other(anyhow::anyhow!("transport error"));
    assert_eq!(
        super::completion_error_detail(&transport),
        "transport error"
    );
}

#[gpui::test]
async fn mid_stream_rejection_surfaces_wire_detail_through_the_port(cx: &mut gpui::TestAppContext) {
    // Behavioral pin of the mid-stream conversion site: a ProviderRejection
    // arriving mid-stream must reach the MCP-server caller as
    // InferenceError::Generation carrying the wire fields, not the bare
    // "Provider returned error" Display.
    let (port, fake, model, _task) =
        test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

    let generate =
        cx.spawn(async move |_cx| port.generate("test", &LLMParameters::default(), None).await);
    // Let the request reach the fake and open its stream.
    cx.run_until_parked();
    fake.send_last_error(
        &model,
        provider_rejection(
            Some(http_client::StatusCode::BAD_GATEWAY),
            "502",
            ProviderErrorCategory::InternalServer,
        ),
    );
    cx.run_until_parked();

    let Err(error) = generate.await else {
        panic!("the injected stream error must fail the generate call");
    };
    let InferenceError::Generation(detail) = error else {
        panic!("mid-stream rejection must surface as Generation, got: {error:?}");
    };
    assert!(detail.contains("OpenRouter"));
    assert!(detail.contains("502"));
    assert!(detail.contains("InternalServer"));
    assert!(detail.contains("Provider returned error"));
}

/// expect: "Repeated transient provider failures open the live inference circuit"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: three sequential requests receive retryable provider rejections
/// post: the next request fails before dispatch with `InferenceError::CircuitOpen`
/// [P2] Constraining: automatic control is bounded to reversible admission denial
#[gpui::test]
async fn transient_provider_storm_opens_live_inference_circuit(cx: &mut gpui::TestAppContext) {
    let (port, fake, model, _task) =
        test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

    for attempt_index in 0..3 {
        let attempt_port = port.clone();
        let prompt = format!("test-{attempt_index}");
        let attempt = cx.spawn(async move |_cx| {
            attempt_port
                .generate(&prompt, &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        fake.send_last_error(
            &model,
            provider_rejection(
                Some(http_client::StatusCode::BAD_GATEWAY),
                "502",
                ProviderErrorCategory::InternalServer,
            ),
        );
        cx.run_until_parked();
        assert!(matches!(attempt.await, Err(InferenceError::Generation(_))));
    }

    assert!(matches!(
        port.generate("blocked", &LLMParameters::default(), None)
            .await,
        Err(InferenceError::CircuitOpen(_))
    ));
}

/// expect: "A successful half-open inference probe restores live service"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: one transient failure opens a zero-delay test circuit
/// post: one probe reaches the provider, succeeds, and closes the observed circuit
#[gpui::test]
async fn successful_live_half_open_probe_closes_circuit(cx: &mut gpui::TestAppContext) {
    let (port, fake, model, _task) = test_port(
        cx,
        Duration::from_secs(300),
        1,
        crate::InferenceResilienceConfig {
            transient_failure_threshold: 1,
            open_duration: Duration::ZERO,
        },
    );

    let failed_port = port.clone();
    let failed = cx.spawn(async move |_cx| {
        failed_port
            .generate("failure", &LLMParameters::default(), None)
            .await
    });
    cx.run_until_parked();
    fake.send_last_error(
        &model,
        provider_rejection(
            Some(http_client::StatusCode::BAD_GATEWAY),
            "502",
            ProviderErrorCategory::InternalServer,
        ),
    );
    cx.run_until_parked();
    assert!(matches!(failed.await, Err(InferenceError::Generation(_))));

    let probe_port = port.clone();
    let probe = cx.spawn(async move |_cx| {
        probe_port
            .generate("probe", &LLMParameters::default(), None)
            .await
    });
    cx.run_until_parked();
    fake.send_last_event(
        &model,
        language_model_core::LanguageModelCompletionEvent::Stop(
            language_model_core::StopReason::EndTurn,
        ),
    );
    fake.end_last(&model);
    cx.run_until_parked();
    assert!(probe.await.is_ok());

    let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
        .await
        .expect("in-process resilience observation");
    assert_eq!(
        observation.snapshot.circuit_state,
        hkask_regulation::InferenceCircuitState::Closed
    );
    let transitions: Vec<_> = observation
        .interventions
        .iter()
        .map(|receipt| receipt.kind)
        .collect();
    assert_eq!(
        transitions,
        vec![
            hkask_regulation::InferenceInterventionKind::CircuitOpened,
            hkask_regulation::InferenceInterventionKind::CircuitHalfOpened,
            hkask_regulation::InferenceInterventionKind::CircuitClosed,
        ]
    );
}

/// expect: "Repeated inference deadlines open the live circuit before more work dispatches"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: three sequential requests exceed the admission-to-completion deadline
/// post: the next request fails before dispatch with `InferenceError::CircuitOpen`
#[gpui::test]
async fn timeout_storm_opens_live_inference_circuit(cx: &mut gpui::TestAppContext) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(2), 1, test_resilience_config());

    for attempt_index in 0..3 {
        let attempt_port = port.clone();
        let prompt = format!("timeout-{attempt_index}");
        let attempt = cx.spawn(async move |_cx| {
            attempt_port
                .generate(&prompt, &LLMParameters::default(), None)
                .await
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(matches!(attempt.await, Err(InferenceError::Timeout(_))));
    }

    assert!(matches!(
        port.generate("blocked", &LLMParameters::default(), None)
            .await,
        Err(InferenceError::CircuitOpen(_))
    ));
}

/// expect: "A request-scoped timeout hint overrides the global deadline"
/// [P1] Motivating: the workload class that knows its horizon sets its
///       own budget — batch OCR queues past the chat-oriented global.
/// pre: the global deadline is 600s; the request hints 2s.
/// post: the request times out at the hint, not the global.
#[gpui::test]
async fn request_timeout_hint_overrides_the_global_deadline(cx: &mut gpui::TestAppContext) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
    let mut params = LLMParameters::default();
    params.timeout_hint_secs = Some(2);
    let attempt_port = port.clone();
    let attempt = cx.spawn(async move |_cx| attempt_port.generate("hinted", &params, None).await);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(
        matches!(attempt.await, Err(InferenceError::Timeout(_))),
        "the 2s hint must fire before the 600s global"
    );
}

/// expect: "A request timeout hint above the server maximum is capped"
/// [P2] Constraining: a misbehaving client cannot request unbounded waits.
/// pre: the hint requests 999999s.
/// post: the deadline fires at the 1800s server cap.
#[gpui::test]
async fn request_timeout_hint_is_capped_at_the_server_maximum(cx: &mut gpui::TestAppContext) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
    let mut params = LLMParameters::default();
    params.timeout_hint_secs = Some(999_999);
    let attempt_port = port.clone();
    let attempt =
        cx.spawn(async move |_cx| attempt_port.generate("uncapped-hint", &params, None).await);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(1801));
    cx.run_until_parked();
    assert!(
        matches!(attempt.await, Err(InferenceError::Timeout(_))),
        "the hint must be capped at {}s, not the requested 999999s",
        super::MAX_REQUEST_TIMEOUT_HINT_SECS
    );
}

/// expect: "A zero timeout hint cannot disable the server deadline"
/// [P1] Motivating: `timeout_hint_secs` is caller-supplied; a zero must
///       not turn `Duration::from_secs(0)` into a disabled deadline that
///       pins an admission permit indefinitely.
/// pre: the server deadline is 600s; the request hints 0.
/// post: the request carries the server deadline, exactly as with no hint.
#[gpui::test]
async fn zero_request_timeout_hint_uses_the_server_deadline(cx: &mut gpui::TestAppContext) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(600), 1, test_resilience_config());
    let no_hint = port.admit(None).expect("admit without hint");
    let server_deadline = no_hint
        .deadline
        .as_ref()
        .map(|deadline| deadline.expires_at)
        .expect("server deadline is enabled");
    drop(no_hint);

    let zero_hint = port.admit(Some(0)).expect("zero hint is not rejected");
    let zero_deadline = zero_hint
        .deadline
        .as_ref()
        .map(|deadline| deadline.expires_at)
        .expect("a zero hint must not disable the deadline");
    assert_eq!(
        zero_deadline, server_deadline,
        "Some(0) must be treated exactly like None"
    );
    drop(zero_hint);

    // Only the server configuration may disable a deadline.
    let (disabled_port, _fake, _model, _task) =
        test_port(cx, Duration::ZERO, 1, test_resilience_config());
    assert!(
        disabled_port
            .admit(Some(0))
            .expect("zero hint with disabled server timeout")
            .deadline
            .is_none(),
        "the server's zero timeout remains the only way to disable the deadline"
    );
    assert!(
        disabled_port
            .admit(Some(5))
            .expect("a real hint still creates a deadline")
            .deadline
            .is_some(),
        "a positive caller hint may enable a deadline even when the server disabled its own"
    );
}

/// expect: "Permanent provider failures remain visible without tripping transient resilience"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: a provider returns a non-retryable rejection
/// post: the circuit stays closed and a permanent-failure receipt is observable
#[gpui::test]
async fn permanent_provider_failure_is_observed_without_opening_circuit(
    cx: &mut gpui::TestAppContext,
) {
    let (port, fake, model, _task) =
        test_port(cx, Duration::from_secs(300), 2, test_resilience_config());
    let attempt_port = port.clone();
    let attempt = cx.spawn(async move |_cx| {
        attempt_port
            .generate("permanent", &LLMParameters::default(), None)
            .await
    });
    cx.run_until_parked();
    fake.send_last_error(
        &model,
        provider_rejection(None, "499", ProviderErrorCategory::Other),
    );
    cx.run_until_parked();
    assert!(matches!(attempt.await, Err(InferenceError::Generation(_))));

    let observation = hkask_regulation::InferenceResilienceSource::observe_since(&port, 0)
        .await
        .expect("in-process resilience observation");
    assert_eq!(
        observation.snapshot.circuit_state,
        hkask_regulation::InferenceCircuitState::Closed
    );
    assert_eq!(observation.permanent_failures.len(), 1);
    assert_eq!(
        observation
            .permanent_failures
            .first()
            .map(|receipt| receipt.kind),
        Some(hkask_regulation::InferencePermanentFailureKind::Provider)
    );
}

#[test]
fn establishment_errors_route_through_the_detail_helper() {
    // The establishment path (stream_completion returning Err before any
    // events) cannot be driven with a ProviderRejection through
    // FakeLanguageModel (its forbidden-request path hardcodes an `Other`
    // error), so the wiring is pinned structurally. The needle
    // is assembled from pieces so this test's own source cannot satisfy
    // it.
    let source = include_str!("../inference_chat.rs");
    let needle = concat!("map_err(inference_error_from_", "completion)");
    assert!(
        source.contains(needle),
        "the stream-establishment path must preserve typed provider classification"
    );
}

// ── build_request_with_images: image attachment targeting ───────────
//
// Images must attach only to the last "user" role message, never to
// "tool" role messages. The old negation matching (`!= "system" &&
// != "assistant"`) would match "tool" as a user message and attach
// images to it. Positive matching on `== "user"` fixes this.
//
// We test via `build_request` which delegates to
// `build_request_with_images` with an empty images slice. To test the
// image-attachment logic directly, we need to verify the `rposition`
// predicate. Since `build_request_with_images` is private, we test the
// behavioral contract: a message array with a "tool" role message
// followed by a "user" message must attach images only to the "user"
// message, not the "tool" message.

#[test]
fn rposition_user_predicate_excludes_tool_role() {
    // This is a pure logic test for the predicate used in
    // build_request_with_images. The predicate is `m.role == "user"`.
    // A "tool" message must NOT match.
    //
    // The bug scenario: a "tool" message appears AFTER the last "user"
    // message. The old negation predicate (`!= "system" && != "assistant"`)
    // would match the "tool" message as the last non-system/non-assistant,
    // attaching images to it instead of the user message.
    let messages = [
        ChatMessage::system("system prompt"),
        ChatMessage::user("user question"),
        ChatMessage {
            role: "assistant".to_string(),
            content: "assistant response".to_string(),
        },
        ChatMessage {
            role: "tool".to_string(),
            content: "tool output".to_string(),
        },
    ];

    // The new predicate `m.role == "user"` must find index 1 (the user
    // message), not index 3 (the "tool" message).
    let last_user_idx = messages.iter().rposition(|m| m.role.as_str() == "user");
    assert_eq!(last_user_idx, Some(1));

    // The old predicate `m.role != "system" && m.role != "assistant"`
    // would find index 3 (the "tool" message) — this is the bug.
    let old_predicate_idx = messages
        .iter()
        .rposition(|m| m.role.as_str() != "system" && m.role.as_str() != "assistant");
    assert_eq!(old_predicate_idx, Some(3)); // would match "tool" — the bug
}

// ── concurrency semaphore bounds in-flight inference calls ─────────
//
// Regression test for the 300s timeout storm. Without the semaphore,
// `LanguageModelInferencePort::new` spawned a detached `cx.spawn` per
// request with no bound. A caller firing on a fixed cadence accumulated
// 100+ in-flight tasks on the GPUI foreground executor, which thrashed
// and timed out. The `max_concurrency` setting (default 96) was dead —
// read into the struct but never consumed.
//
// This test fires 5 requests with `max_concurrency = 2` against a
// `FakeLanguageModel` that never completes streams on its own. The
// semaphore must block the 3rd request from reaching `stream_completion`,
// so `completion_count()` (open stream senders) must never exceed 2.
#[gpui::test]
async fn concurrency_semaphore_bounds_in_flight_calls(cx: &mut gpui::TestAppContext) {
    let (port, fake, model, _task) =
        test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

    // Start 4 calls
    // Fire 5 non-streaming requests. Each returns a future that resolves
    // when the reply arrives — but the FakeLanguageModel never completes
    // streams, so these futures stay pending. The semaphore should block
    // requests 3-5 from reaching `stream_completion`.
    //
    // We join all 5 futures in a single spawned task so they are polled
    // concurrently by the foreground executor. Without spawning, the
    // returned `BoxFuture`s are never polled and the requests never reach
    // the receiver task.
    let _all_requests = cx.spawn(async move |_cx| {
        let futs: Vec<_> = (0..5)
            .map(|_| {
                port.generate(
                    "test",
                    &hkask_types::template::LLMParameters::default(),
                    None,
                )
            })
            .collect();
        // Drive all 5 concurrently. They will all stay pending because
        // the FakeLanguageModel never completes streams.
        futures::future::join_all(futs).await
    });

    // Let the foreground executor drain the spawned tasks. The first 2
    // acquire permits and reach `stream_completion`; the remaining 3 block
    // on `semaphore.acquire().await`.
    cx.run_until_parked();

    // Only 2 streams should be open — the semaphore blocked the rest.
    assert_eq!(
        fake.completion_count(),
        2,
        "max_concurrency=2 must bound in-flight stream_completion calls to 2; \
         got {} — the semaphore is not enforcing the limit",
        fake.completion_count()
    );

    // Close one fake stream — regardless of its terminal validity, dropping
    // the request releases a permit and allows the 3rd request through.
    let first_request = fake
        .pending_completions_for(&model)
        .into_iter()
        .next()
        .unwrap();
    fake.end_stream(&model, &first_request);
    cx.run_until_parked();

    assert_eq!(
        fake.completion_count(),
        2,
        "after completing one stream, the next queued request should acquire \
         the released permit — expected 2 open streams, got {}",
        fake.completion_count()
    );
}

/// expect: "Queue wait and stalled stream drain share the admission deadline" [P1]
#[gpui::test]
async fn queued_and_established_requests_share_deadline(cx: &mut gpui::TestAppContext) {
    let (port, fake, _model, _receiver) =
        test_port(cx, Duration::from_secs(2), 1, test_resilience_config());
    let first = {
        let port = port.clone();
        cx.spawn(async move |_| {
            port.generate("first", &LLMParameters::default(), None)
                .await
        })
    };
    let queued = {
        let port = port.clone();
        cx.spawn(async move |_| {
            port.generate("queued", &LLMParameters::default(), None)
                .await
        })
    };
    cx.run_until_parked();
    assert_eq!(fake.completion_count(), 1);
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(matches!(first.await, Err(InferenceError::Timeout(_))));
    assert!(matches!(queued.await, Err(InferenceError::Timeout(_))));
    assert_eq!(
        fake.completion_count(),
        1,
        "expired queued request must never dispatch"
    );
    assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(port.admission.available_permits(), 2);
}

/// expect: "Streaming deadlines start at admission, even before the receiver polls, and cover the drain" [P1]
#[gpui::test]
async fn streaming_deadline_covers_unpolled_queue_and_drain(cx: &mut gpui::TestAppContext) {
    use futures::StreamExt;
    for poll_receiver in [false, true] {
        let (port, fake, _model, _receiver) =
            test_port(cx, Duration::from_secs(2), 1, test_resilience_config());
        let mut stream = port.generate_stream("stream", &LLMParameters::default(), None);
        assert_eq!(port.admission.available_permits(), 1);
        if poll_receiver {
            cx.run_until_parked();
            assert_eq!(fake.completion_count(), 1);
        }
        // advance_clock runs ready tasks first; advance only the clock to
        // exercise admission before the receiver's first poll.
        cx.dispatcher
            .scheduler()
            .clock()
            .advance(Duration::from_secs(3));
        cx.run_until_parked();
        assert!(matches!(
            stream.next().await,
            Some(Err(InferenceError::Timeout(_)))
        ));
        assert!(stream.next().await.is_none());
        assert_eq!(fake.completion_count(), usize::from(poll_receiver));
        assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(port.admission.available_permits(), 2);
    }
}

/// expect: "Disabled deadlines still allow cancellation to release active work" [P1]
#[gpui::test]
async fn streaming_cancellation_releases_permits_with_disabled_deadline(
    cx: &mut gpui::TestAppContext,
) {
    let (port, _fake, _model, _receiver) =
        test_port(cx, Duration::ZERO, 1, test_resilience_config());
    let stream = port.generate_stream("stream", &LLMParameters::default(), None);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(3600));
    cx.run_until_parked();
    assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 1);
    drop(stream);
    cx.run_until_parked();
    assert_eq!(port.in_flight.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(port.admission.available_permits(), 2);
}

// ── tool_choice: Any for the structured result protocol ─────────────
//
// When a structured-output tool (emit_result) is offered, the built
// request must carry tool_choice: Any ("required" in OpenAI's API) so
// the provider enforces a tool call instead of prose — the executor
// extracts args from tool_calls[0], and parse_json_response cannot
// recover JSON from free text. Without tools, tool_choice must stay
// None: forcing a tool call when no tool was offered is an invalid
// request.
#[gpui::test]
async fn structured_emit_result_remains_required(cx: &mut gpui::TestAppContext) {
    let (port, _fake, _model, _task) =
        test_port(cx, Duration::from_secs(300), 2, test_resilience_config());

    let messages = [ChatMessage::user(
        "Execute the instructions above.".to_string(),
    )];
    let parameters = LLMParameters::default();
    let tools = [ChatToolDefinition {
        tool_type: "function".to_string(),
        function: ChatToolFunction {
            name: "emit_result".to_string(),
            description: "Emit the structured result.".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {},
            }),
        },
    }];

    let with_tools = port.build_request(&messages, &parameters, Some(&tools));
    assert!(
        matches!(with_tools.tool_choice, Some(LanguageModelToolChoice::Any)),
        "a sole structured result tool must remain required"
    );

    let empty_tools = port.build_request(&messages, &parameters, Some(&[]));
    assert!(empty_tools.tool_choice.is_none());
    let without_tools = port.build_request(&messages, &parameters, None);
    assert!(
        without_tools.tool_choice.is_none(),
        "without tools, tool_choice must be None — forcing a tool call \
         with no tools offered would make the request invalid"
    );
}
