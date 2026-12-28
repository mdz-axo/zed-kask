use super::*;
use crate::thread_turns::SHARED_TURN_PREFIX;
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_types::InferenceError;
use hkask_types::InferenceResult;
use hkask_types::InferenceUsage;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Distillation publishes only lessons that embedded (the
/// embed-at-publish contract, therapy 2026-10-08 F002), so every test
/// that expects publication needs the embedding model env resolved —
/// the documented one-shot set_var pattern (crate header;
/// tool_behavior.rs precedent). `Once` keeps it a single process-wide
/// set; no other unit test in this binary reads the variable.
static EMBEDDING_MODEL_ENV: std::sync::Once = std::sync::Once::new();
pub(crate) fn ensure_embedding_model_env() {
    EMBEDDING_MODEL_ENV.call_once(|| {
        unsafe { std::env::set_var("HKASK_EMBEDDING_MODEL", "test-embedding-model") };
        // D100 Phase 2 (2026-11-06): private-marked rows embed through
        // the private leg's model — the distillation pin's private-marked
        // lesson needs it set alongside the configured model (the
        // one-shot pattern; a later test cannot unset a sibling's write).
        unsafe {
            std::env::set_var("HKASK_PRIVATE_EMBEDDING_MODEL", "ollama/test-private-model")
        };
    });
}

fn test_store() -> hkask_memory::MemoryStore {
    test_store_with_driver().0
}

fn test_store_with_driver() -> (
    hkask_memory::MemoryStore,
    Arc<dyn hkask_storage::DatabaseDriver>,
) {
    // The embedding-model env lives here, not only in `test_store()`: the
    // SQL-trigger atomicity tests call this variant directly and expect
    // real publication attempts. Under nextest each test runs in its own
    // process and cannot inherit a sibling's set_var — without this call
    // the embed gate failed before the trigger could fire, so
    // lesson_store_failure red-failed and watermark_failure passed
    // vacuously (embed-failure outcome equals the trigger-failure one).
    ensure_embedding_model_env();
    let driver = SqliteDriver::in_memory_driver();
    let h_mem_store = hkask_storage::HMemStore::from_driver(Arc::clone(&driver));
    let embedding_store = hkask_storage::EmbeddingStore::from_driver(
        Arc::clone(&driver),
        hkask_storage::embedding_dim(),
    )
    .expect("embedding store");
    (
        hkask_memory::MemoryStore::new(h_mem_store, embedding_store),
        driver,
    )
}

fn turn_h_mem(
    store: &hkask_memory::MemoryStore,
    thread_id: &str,
    user_input: &str,
    agent_response: &str,
    observed_at: chrono::DateTime<chrono::Utc>,
    webid: WebID,
) -> hkask_storage::HMemId {
    // The real chunk shape: a plain string with role prefixes inline.
    let h_mem = HMem::new_fixture(
        &format!("{SHARED_TURN_PREFIX}{thread_id}"),
        "chunk:0",
        serde_json::json!(format!("user: {user_input}\n\nassistant: {agent_response}")),
        webid,
    );
    let mut h_mem = h_mem;
    h_mem.observed_at = observed_at;
    store.store(h_mem).expect("store turn");
    // Re-read to get the id the store assigned.
    store
        .h_mems_by_entity_prefix(&format!("{SHARED_TURN_PREFIX}{thread_id}"))
        .expect("query turns")
        .into_iter()
        .find(|h| h.observed_at == observed_at)
        .map(|h| h.id)
        .expect("stored turn id")
}

/// A fixed embedding batch for the scripted ports — one 1024-wide
/// vector per text, mirroring what the real embedding port returns.
fn scripted_embedding_batch(texts: &[String]) -> hkask_types::EmbeddingBatch {
    hkask_types::EmbeddingBatch {
        vectors: texts.iter().map(|_| vec![0.25; 1024]).collect(),
        requested_model: "test-embedding-model".to_string(),
        actual_model: Some("test-embedding-model".to_string()),
        usage: InferenceUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            reported: false,
        },
    }
}

/// Embedding impl shared by the scripted test ports: publication
/// requires a working embed (the embed-at-publish contract, therapy
/// 2026-10-08 F002), so every port used by a test that expects lessons
/// to publish carries it.
macro_rules! impl_scripted_embed {
    () => {
        fn embed<'a>(&'a self, _model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
            let batch = scripted_embedding_batch(texts);
            Box::pin(async move { Ok(batch) })
        }

        fn embed_with_dimensions<'a>(
            &'a self,
            model: &str,
            texts: &[String],
            dimensions: Option<u32>,
        ) -> hkask_types::EmbedWithIdentityFuture<'a> {
            // Explicit width routing (not the trait default): lesson
            // publication recalls prior lessons through the width-bearing
            // path with the store's width, and the scripted batch embeds
            // at 1024 — a mismatch is a test bug, asserted here.
            if let Some(d) = dimensions {
                debug_assert_eq!(d as usize, 1024);
            }
            self.embed_with_identity(model, texts)
        }
    };
}

/// Scripted distillation port: returns a fixed response for every
/// `generate` call after `failures` transient errors; `embed` returns a
/// fixed vector batch (publication requires it — the embed-at-publish
/// contract, therapy 2026-10-08 F002).
struct ScriptedDistillPort {
    response: String,
    failures: std::sync::atomic::AtomicUsize,
}

impl hkask_types::InferencePort for ScriptedDistillPort {
    impl_scripted_embed!();
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        // Decide (and count) the failure synchronously so the returned
        // future captures no reference to self.
        if self
            .failures
            .try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |remaining| remaining.checked_sub(1),
            )
            .is_ok()
        {
            let error = InferenceError::Timeout("transient test failure".to_string());
            return Box::pin(async move { Err(error) });
        }
        let text = self.response.clone();
        Box::pin(async move { Ok(test_inference_result(text)) })
    }
}

/// One `InferenceResult` for the scripted test ports — the five ports
/// below each carried a copy of this literal before the helper (the
/// 2026-10-09 duplication-ratchet diagnosis measured three of those
/// copies as net-new intra-file clusters).
fn test_inference_result(text: String) -> InferenceResult {
    InferenceResult {
        text,
        model: "test-model".to_string(),
        usage: InferenceUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            reported: false,
        },
        finish_reason: "stop".to_string(),
        tool_calls: Vec::new(),
        reasoning: None,
    }
}

/// Port with a bounded failing embed path (the F002 pin): `generate`
/// always works; `embed` errors for the first `embed_failures` calls
/// then succeeds — publication must block on the failures and retry
/// with the watermark unadvanced.
struct FlakyEmbedPort {
    response: String,
    embed_failures: std::sync::atomic::AtomicUsize,
}

impl hkask_types::InferencePort for FlakyEmbedPort {
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        let text = self.response.clone();
        Box::pin(async move { Ok(test_inference_result(text)) })
    }

    fn embed<'a>(&'a self, _model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
        if self
            .embed_failures
            .try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |remaining| remaining.checked_sub(1),
            )
            .is_ok()
        {
            let error = hkask_types::EmbeddingGenerationError::Connection(
                "transient test embed failure".to_string(),
            );
            return Box::pin(async move { Err(error) });
        }
        let batch = scripted_embedding_batch(texts);
        Box::pin(async move { Ok(batch) })
    }

    fn embed_with_dimensions<'a>(
        &'a self,
        model: &str,
        texts: &[String],
        dimensions: Option<u32>,
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        // Explicit width routing (not the trait default): publication
        // passes the store's width; delegate to this port's
        // failure-counting `embed` (the F002 pin — transient embed
        // failures block publication and retry) via the identity
        // default. The scripted batch embeds at 1024 — a request
        // mismatch is a test bug, asserted here.
        if let Some(d) = dimensions {
            debug_assert_eq!(d as usize, 1024);
        }
        self.embed_with_identity(model, texts)
    }
}

fn lesson_response(entity: &str, attribute: &str, text: &str, evidence: &[&str]) -> String {
    let evidence: Vec<String> = evidence.iter().map(|id| id.to_string()).collect();
    serde_json::json!([{
        "entity": entity,
        "attribute": attribute,
        "text": text,
        "evidence": evidence,
        "mutable_state": false,
        "state_provenance": null,
    }])
    .to_string()
}

/// A never-failing scripted port answering `response` — the common
/// fixture of the publication tests. The failure-counting variant
/// constructs `ScriptedDistillPort` explicitly.
fn scripted_port(response: String) -> ScriptedDistillPort {
    ScriptedDistillPort {
        response,
        failures: std::sync::atomic::AtomicUsize::new(0),
    }
}

/// A prompt-recording per-call-responses port starting at call zero —
/// the fixture of the batching tests.
fn scripted_responses(responses: Vec<String>) -> ScriptedResponsesPort {
    ScriptedResponsesPort {
        responses,
        calls: std::sync::atomic::AtomicUsize::new(0),
        prompts: std::sync::Mutex::new(Vec::new()),
    }
}

/// The common distillation pass: default idle window, one-hour scan
/// cutoff, no revisit threads, and the test model override. The
/// failure-injection and model-routing tests call `distill_store`
/// directly for their varying windows and models.
async fn distill_default(
    store: &hkask_memory::MemoryStore,
    port: &impl hkask_types::InferencePort,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
) -> DistillationOutcome {
    distill_store(
        store,
        port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        Some("ollama/test-private-classifier"),
    )
    .await
}

/// The failure-injection pass: a 60-second idle window and the epoch
/// scan cutoff, so the seeded turn is idle-eligible and the scan sees
/// everything. The retry call varies `now` and its revisit thread, so
/// it stays an explicit `distill_store`.
async fn distill_from_epoch(
    store: &hkask_memory::MemoryStore,
    port: &impl hkask_types::InferencePort,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
) -> DistillationOutcome {
    distill_store(
        store,
        port,
        webid,
        now,
        60,
        chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
        &[],
        Some("test-model"),
        None,
    )
    .await
}

/// expect: "A lesson-store failure cannot mark its source turns as distilled."
#[tokio::test]
async fn lesson_store_failure_does_not_advance_the_watermark() {
    let (store, driver) = test_store_with_driver();
    let webid = WebID::new();
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "atomic-publication",
        "What must be durable?",
        "Lessons before acknowledgment.",
        now - chrono::Duration::hours(2),
        webid,
    );
    driver
        .execute_batch(
            "CREATE TRIGGER fail_distilled_lesson \
             BEFORE INSERT ON hmems \
             WHEN NEW.entity = 'atomic-failure-lesson' \
             BEGIN SELECT RAISE(FAIL, 'injected lesson failure'); END;",
        )
        .expect("install failure trigger");
    let port = scripted_port(lesson_response(
        "atomic-failure-lesson",
        "publication_order",
        "The watermark follows durable lessons.",
        &[&turn_id.to_string()],
    ));

    let outcome = distill_from_epoch(&store, &port, webid, now).await;

    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(outcome.publication_failures, 1);
    assert!(
        outcome.threads_pending.contains_key("atomic-publication"),
        "the failed batch must remain pending for retry"
    );
    assert!(
        store
            .h_mems_by_entity_prefix("curator:distilled:atomic-publication")
            .expect("query watermarks")
            .is_empty(),
        "the source turns must not be acknowledged before their lesson is durable"
    );

    driver
        .execute_batch("DROP TRIGGER fail_distilled_lesson;")
        .expect("remove failure trigger");
    let recovered = distill_store(
        &store,
        &port,
        webid,
        now + chrono::Duration::minutes(1),
        60,
        chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
        &["atomic-publication".to_string()],
        Some("test-model"),
        None,
    )
    .await;

    assert_eq!(recovered.lessons_inserted, 1);
    assert_eq!(recovered.publication_failures, 0);
    assert_eq!(
        store
            .h_mems_by_entity_prefix("atomic-failure-lesson")
            .expect("query lessons")
            .len(),
        1,
        "retry publishes the lesson exactly once"
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:atomic-publication")
            .expect("query watermarks")
            .len(),
        1,
        "retry publishes one watermark after the lesson"
    );
}

/// expect: "A failing watermark rolls back lessons published by the real distillation path."
#[tokio::test]
async fn watermark_failure_rolls_back_the_distillation_batch() {
    let (store, driver) = test_store_with_driver();
    let webid = WebID::new();
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "watermark-rollback",
        "What does the watermark prove?",
        "That the lesson committed with it.",
        now - chrono::Duration::hours(2),
        webid,
    );
    driver
        .execute_batch(
            "CREATE TRIGGER fail_distillation_watermark \
             BEFORE INSERT ON hmems \
             WHEN NEW.entity = 'curator:distilled:watermark-rollback' \
             BEGIN SELECT RAISE(FAIL, 'injected watermark failure'); END;",
        )
        .expect("install watermark failure trigger");
    let port = scripted_port(lesson_response(
        "watermark-rollback-lesson",
        "atomicity",
        "Lesson and watermark share one commit.",
        &[&turn_id.to_string()],
    ));

    let outcome = distill_from_epoch(&store, &port, webid, now).await;

    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(outcome.publication_failures, 1);
    assert!(outcome.threads_pending.contains_key("watermark-rollback"));
    assert!(
        store
            .h_mems_by_entity_prefix("watermark-rollback-lesson")
            .expect("query lessons")
            .is_empty(),
        "the lesson inserted before the failing watermark must roll back"
    );
    assert!(
        store
            .h_mems_by_entity_prefix("curator:distilled:watermark-rollback")
            .expect("query watermarks")
            .is_empty()
    );
}

/// Records the model override each `generate_with_model` call
/// receives, then answers with `response` — pins the distillation
/// pass's model routing (the port default is reasoning-mandatory and
/// rejects the pass's non-thinking parameters, the five-day total
/// failure the 2026-09-09 repair ends).
struct ModelRecordingPort {
    response: String,
    seen_model: std::sync::Mutex<Vec<Option<String>>>,
}

impl hkask_types::InferencePort for ModelRecordingPort {
    impl_scripted_embed!();
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        // If distillation regresses to the model-less `generate`, the
        // routing pin below fails with this visible error.
        Box::pin(async move {
            Err(InferenceError::Timeout(
                "distillation must call generate_with_model, not generate".to_string(),
            ))
        })
    }

    fn generate_with_model(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        model_override: Option<&str>,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        self.seen_model
            .lock()
            .expect("model recorder mutex")
            .push(model_override.map(str::to_string));
        let text = self.response.clone();
        Box::pin(async move { Ok(test_inference_result(text)) })
    }
}

/// The 2026-09-09 wiring repair: distillation routes its extraction
/// call to the configured non-thinking model, never the port default.
#[tokio::test]
async fn distill_store_routes_extraction_to_the_configured_model() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-model",
        "please proceed",
        "done — all green",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = ModelRecordingPort {
        response: lesson_response(
            "probe-entity",
            "probe-attribute",
            "probe lesson",
            &[&turn_id.to_string()],
        ),
        seen_model: std::sync::Mutex::new(Vec::new()),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("OpenRouter/z-ai/glm-5.2"),
        None,
    )
    .await;
    assert_eq!(outcome.lessons_inserted, 1);
    assert_eq!(
        port.seen_model.lock().expect("recorder mutex").as_slice(),
        &[Some("OpenRouter/z-ai/glm-5.2".to_string())],
        "the extraction call must carry the configured model override"
    );
}

/// The refuse-on-None ruling (operator 2026-10-09, the d58fd87b class):
/// an unset classifier model refuses the pass — never a silent fallback
/// to the port-default chat model (which can be thinking-mandatory →
/// every batch failed per pass). The refusal holds the cursor
/// (scan_failed) so un-distilled turns stay visible to a healed pass,
/// and makes no generate call.
#[tokio::test]
async fn distill_store_refuses_without_a_model_and_never_serves_the_default() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    turn_h_mem(
        &store,
        "t-refuse",
        "please proceed",
        "done — all green",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = ModelRecordingPort {
        response: lesson_response(
            "refused-entity",
            "refused-attribute",
            "must never be distilled without a model",
            &["00000000-0000-0000-0000-000000000000"],
        ),
        seen_model: std::sync::Mutex::new(Vec::new()),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        None,
        None,
    )
    .await;
    assert!(
        outcome.scan_failed,
        "an unset model must refuse the pass (the cursor must not advance past \
         un-distilled turns)"
    );
    assert!(
        port.seen_model.lock().expect("recorder mutex").is_empty(),
        "no generate call on refusal — the default chat model is never served"
    );
    assert_eq!(outcome.lessons_inserted, 0);
}

/// A generate failure is counted as an extraction failure so the
/// stalled-pass regulation span has a real signal, and the thread
/// stays pending for retry (watermark not advanced).
#[tokio::test]
async fn extraction_failures_are_counted_and_the_thread_stays_pending() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    turn_h_mem(
        &store,
        "t-fail",
        "please proceed",
        "done — all green",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(1),
        response: "[]".to_string(),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.extraction_failures, 1);
    assert_eq!(outcome.threads_distilled, 0);
    assert!(
        outcome.threads_pending.contains_key("t-fail"),
        "the failed thread must stay pending for the next pass"
    );
}

/// Fails on the Nth `generate` call (1-based), succeeds otherwise —
/// pins the batch loop's partial-failure semantics: a mid-thread
/// batch failure must leave earlier batches covered and later turns
/// pending.
struct CallCountingPort {
    response: String,
    fail_on_call: usize,
    calls: std::sync::atomic::AtomicUsize,
}

impl hkask_types::InferencePort for CallCountingPort {
    impl_scripted_embed!();
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if call == self.fail_on_call {
            return Box::pin(async move {
                Err(InferenceError::Timeout(
                    "scripted batch failure".to_string(),
                ))
            });
        }
        let text = self.response.clone();
        Box::pin(async move { Ok(test_inference_result(text)) })
    }
}

/// Store `count` turns for one thread, one per second, and return
/// their ids oldest-first.
fn seed_turns(
    store: &hkask_memory::MemoryStore,
    thread_id: &str,
    count: usize,
    webid: WebID,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<hkask_storage::HMemId> {
    (0..count)
        .map(|offset| {
            turn_h_mem(
                store,
                thread_id,
                &format!("user: turn {offset}"),
                &format!("assistant: response {offset}"),
                now - chrono::Duration::seconds(600) + chrono::Duration::seconds(offset as i64),
                webid,
            )
        })
        .collect()
}

/// The 2026-09-09 coverage repair: a thread with more pending turns
/// than one prompt holds is distilled in oldest-first batches, each
/// batch advancing its own watermark — every turn is shown to the
/// model exactly once before the watermark covering it advances
/// (the single-prompt form marked early turns extracted without ever
/// showing them, then the forgetting pass deleted them as covered).
#[tokio::test]
async fn long_threads_distill_in_batches_with_per_batch_watermarks() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-batch", 15, webid, now);
    // Two batches extract two DISTINCT lessons — the dedup guard
    // (therapy 2026-10-08 F001) skips identical re-extractions, so the
    // batching intent (every turn shown exactly once, per-batch
    // watermarks) is pinned with different texts per batch.
    let port = scripted_responses(vec![
        lesson_response(
            "batch-entity",
            "batch-attribute",
            "batch lesson one",
            &[&turns[11].to_string()],
        ),
        lesson_response(
            "batch-entity",
            "batch-attribute",
            "batch lesson two",
            &[&turns[14].to_string()],
        ),
    ]);
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.threads_examined, 1);
    assert_eq!(outcome.threads_distilled, 1);
    assert_eq!(
        outcome.lessons_inserted, 2,
        "both batches (12 turns + 3 turns) must extract"
    );
    assert_eq!(outcome.extraction_failures, 0);
    let watermarks = store
        .h_mems_by_entity_prefix("curator:distilled:t-batch")
        .expect("watermarks");
    assert_eq!(
        watermarks.len(),
        1,
        "each successful batch must atomically replace the prior coverage marker"
    );
    let turn15 = store
        .h_mems_by_entity_prefix("curator:thread:t-batch")
        .expect("turns")
        .into_iter()
        .find(|h| {
            h.observed_at
                == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(14)
        })
        .expect("turn 15");
    assert_eq!(
        parse_watermark_through(&watermarks[0]),
        Some(turn15.observed_at),
        "the one surviving watermark must cover the thread's newest turn"
    );
}

/// Multiple markers are invalid latest-only control state. Distillation
/// leaves the thread pending and neither calls inference nor rewrites them.
#[tokio::test]
async fn distillation_rejects_multiple_watermarks_for_one_thread() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-duplicate-markers", 1, webid, now);
    for offset in [700, 650] {
        let mut watermark = HMem::new_fixture(
            "curator:distilled:t-duplicate-markers",
            "distilled_through",
            serde_json::json!({
                "through": (now - chrono::Duration::seconds(offset)).to_rfc3339(),
                "turns": 1
            }),
            webid,
        );
        watermark.observed_at = now - chrono::Duration::seconds(offset);
        store.store(watermark).expect("seed duplicate watermark");
    }
    let port = CallCountingPort {
        response: lesson_response(
            "should-not-publish",
            "fact",
            "duplicate control state must block publication",
            &[&turns[0].to_string()],
        ),
        fail_on_call: 0,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };

    let outcome = distill_default(&store, &port, webid, now).await;
    assert!(outcome.threads_pending.contains_key("t-duplicate-markers"));
    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(
        port.calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "inference must not run against invalid control state"
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t-duplicate-markers")
            .expect("watermarks")
            .len(),
        2,
        "distillation does not reconcile invalid marker state"
    );
}

/// A mid-thread batch failure leaves earlier batches covered (their
/// watermarks stand) and the failed batch's turns pending — the next
/// pass re-covers exactly the remainder, not the whole thread.
#[tokio::test]
async fn batch_failure_keeps_earlier_batches_covered_and_remaining_pending() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-partial", 15, webid, now);
    let failing = CallCountingPort {
        response: lesson_response(
            "partial-entity",
            "partial-attribute",
            "partial lesson",
            &[&turns[0].to_string()],
        ),
        fail_on_call: 2,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let outcome = distill_default(&store, &failing, webid, now).await;
    assert_eq!(outcome.extraction_failures, 1);
    assert_eq!(
        outcome.threads_distilled, 0,
        "a partial thread is not distilled"
    );
    assert!(outcome.threads_pending.contains_key("t-partial"));
    let watermarks = store
        .h_mems_by_entity_prefix("curator:distilled:t-partial")
        .expect("watermarks");
    assert_eq!(
        watermarks.len(),
        1,
        "only the succeeded batch advanced a watermark"
    );
    let covered = parse_watermark_through(&watermarks[0]).expect("through");
    let turn12 = store
        .h_mems_by_entity_prefix("curator:thread:t-partial")
        .expect("turns")
        .into_iter()
        .find(|h| {
            h.observed_at
                == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(11)
        })
        .expect("turn 12");
    assert_eq!(covered, turn12.observed_at);

    // Second pass with a working port: only the 3 remaining turns are
    // pending — one batch, covering the thread's newest turn.
    let working = CallCountingPort {
        response: lesson_response(
            "partial-entity",
            "partial-attribute",
            "partial lesson two",
            &[&turns[14].to_string()],
        ),
        fail_on_call: 0,
        calls: std::sync::atomic::AtomicUsize::new(0),
    };
    let second = distill_default(&store, &working, webid, now).await;
    assert_eq!(second.threads_distilled, 1);
    assert_eq!(second.lessons_inserted, 1);
    assert_eq!(
        working.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the retry must process only the 3 remaining turns, not the whole thread"
    );
    let turn15 = store
        .h_mems_by_entity_prefix("curator:thread:t-partial")
        .expect("turns")
        .into_iter()
        .find(|h| {
            h.observed_at
                == now - chrono::Duration::seconds(600) + chrono::Duration::seconds(14)
        })
        .expect("turn 15");
    let watermarks_after = store
        .h_mems_by_entity_prefix("curator:distilled:t-partial")
        .expect("watermarks");
    assert_eq!(
        watermarks_after.len(),
        1,
        "retry must replace the earlier partial-coverage marker"
    );
    assert!(
        watermarks_after
            .iter()
            .filter_map(parse_watermark_through)
            .any(|through| through == turn15.observed_at),
        "the retry's watermark must cover the thread's newest turn"
    );
}

/// Returns scripted per-call responses and records every prompt —
/// pins the cross-batch dedup context: later batch prompts must carry
/// earlier batches' lessons (entity slug + text) so the model neither
/// re-extracts them nor drifts the slug.
struct ScriptedResponsesPort {
    responses: Vec<String>,
    calls: std::sync::atomic::AtomicUsize,
    prompts: std::sync::Mutex<Vec<String>>,
}

impl hkask_types::InferencePort for ScriptedResponsesPort {
    impl_scripted_embed!();
    fn generate(
        &self,
        prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>>
    {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let text = self
            .responses
            .get(call)
            .cloned()
            .unwrap_or_else(|| "[]".to_string());
        self.prompts
            .lock()
            .expect("prompt recorder mutex")
            .push(prompt.to_string());
        Box::pin(async move { Ok(test_inference_result(text)) })
    }
}

/// The 2026-09-09 audit's root-cause fix: lessons extracted by an
/// earlier batch appear in later batch prompts with an explicit
/// do-not-re-extract instruction — without this, each batch
/// independently rediscovered the same fact under a fresh entity
/// slug (239 same-thread near-duplicate pairs measured).
#[tokio::test]
async fn prior_lessons_reach_later_batch_prompts() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-prior", 15, webid, now);
    let port = scripted_responses(vec![
        lesson_response(
            "prior-slug-entity",
            "prior-attribute",
            "prior lesson text",
            &[&turns[0].to_string()],
        ),
        "[]".to_string(),
    ]);
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 1);
    let prompts = port.prompts.lock().expect("prompts").clone();
    assert_eq!(prompts.len(), 2, "a 15-turn thread distills in two batches");
    assert!(
        !prompts[0].contains("Lessons already extracted"),
        "the first batch has no prior lessons"
    );
    assert!(
        prompts[1].contains("Lessons already extracted"),
        "the second batch must see the first batch's lessons"
    );
    assert!(
        prompts[1].contains("prior-slug-entity"),
        "the prior lesson's entity slug must appear so the model reuses it"
    );
    assert!(
        prompts[1].contains("Do NOT re-extract"),
        "the dedup instruction must be explicit"
    );
}

/// Existing lessons from an earlier distillation pass must seed the same
/// key-reuse context as lessons from an earlier batch in the current pass.
/// Otherwise a later turn in a long-lived thread mints a fresh slug for an
/// already-known lesson after every restart.
#[tokio::test]
async fn prior_cross_pass_lessons_reach_the_next_prompt() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-cross-pass",
        "remember the stable publication contract",
        "the same entity key should be reused",
        now - chrono::Duration::seconds(600),
        webid,
    );
    store
        .store(
            HMem::new_fixture(
                "stable-publication-contract",
                "key-reuse",
                serde_json::json!({
                    "text": "Reuse the stable publication key across passes.",
                    "evidence": [turn_id.to_string()],
                    "source_thread": "t-cross-pass"
                }),
                webid,
            )
            .with_confidence(hkask_types::Confidence::new(0.5)),
        )
        .expect("seed prior lesson");
    let port = scripted_responses(vec!["[]".to_string()]);

    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.extraction_failures, 0);
    let prompts = port.prompts.lock().expect("prompts");
    assert_eq!(prompts.len(), 1);
    assert!(
        prompts[0].contains("stable-publication-contract"),
        "cross-pass prior lesson key must be available for exact reuse"
    );
    assert!(prompts[0].contains("Do NOT re-extract"));
}

/// expect: "Mutable implementation status never becomes a timeless lesson without source and version provenance."
/// [P8] Motivating: Semantic Grounding — current state needs an authority and validity point.
/// [P2] Constraining: Transparent Imperfection — missing provenance is skipped and surfaced.
/// pre: the model marks a candidate mutable_state but omits state_provenance
/// post: the candidate is skipped and no lesson h_mem is published
#[tokio::test]
async fn mutable_state_lesson_without_provenance_is_rejected() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-mutable-state",
        "the server currently has five tools",
        "store this current implementation status",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = scripted_port(
        serde_json::json!([{
            "entity": "server-tool-count",
            "attribute": "current-count",
            "text": "The server currently exposes five tools.",
            "evidence": [turn_id.to_string()],
            "mutable_state": true
        }])
        .to_string(),
    );

    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(outcome.lessons_skipped, 1);
    assert!(
        store
            .h_mems_by_entity_prefix("server-tool-count")
            .expect("query")
            .is_empty(),
        "unproven mutable status must not be published"
    );
}

/// FR-4 (D-2): a lesson distilled from private-marked turn chunks
/// carries their origin — the batch derivation in `distill_store` is
/// private if ANY source chunk is private (fail-closed), and the mark
/// was stamped at the turn-completion ingest seam, never by the model
/// (the lesson JSON offers no field to claim).
#[tokio::test]
async fn a_lesson_from_private_marked_turns_lands_private() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();

    // A private-marked turn chunk — the shape the turn-completion
    // ingest writes for a D100-marked thread. The mark must taint the
    // lesson distilled from it.
    let private_turn = {
        let h_mem = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-private-origin"),
            "chunk:0",
            serde_json::json!(
                "user: work on the private leg\n\nassistant: a distilled lesson follows"
            ),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        let mut h_mem = h_mem;
        h_mem.observed_at = now - chrono::Duration::seconds(600);
        store.store(h_mem).expect("store private turn");
        store
            .h_mems_by_entity_prefix(&format!("{SHARED_TURN_PREFIX}t-private-origin"))
            .expect("query turns")
            .into_iter()
            .find(|h| h.observed_at == now - chrono::Duration::seconds(600))
            .expect("stored private turn")
    };

    let port = scripted_port(
        serde_json::json!([{
            "entity": "private-origin-lesson",
            "attribute": "privacy-taint",
            "text": "Lessons distilled from private turns stay private.",
            "evidence": [private_turn.id.to_string()],
            "mutable_state": false
        }])
        .to_string(),
    );

    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the lesson published — outcome: {outcome:?}"
    );
    let lessons = store
        .h_mems_by_entity_prefix("private-origin-lesson")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1, "one lesson published");
    assert_eq!(
        lessons[0].inference_provenance,
        hkask_types::InferenceProvenance::PrivateInference,
        "a lesson distilled from private-marked turn chunks inherits the \
         private mark — it must not recall into public contexts"
    );
}

/// CU-19 (b): the distillation batch prompt carries the turns' content —
/// a batch holding private-marked turns generates through the private
/// leg's LOCAL classifier model only, never the configured cloud
/// classifier (the D100 never-widen rule).
#[tokio::test]
async fn a_private_batch_extracts_through_the_private_classifier_model() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let private_turn = {
        let h_mem = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-private-model"),
            "chunk:0",
            serde_json::json!("user: private work\n\nassistant: a private lesson follows"),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        let mut h_mem = h_mem;
        h_mem.observed_at = now - chrono::Duration::seconds(600);
        let id = h_mem.id;
        store.store(h_mem).expect("store private turn");
        id
    };
    let port = ModelRecordingPort {
        response: lesson_response(
            "private-probe-entity",
            "private-probe-attribute",
            "a private lesson",
            &[&private_turn.to_string()],
        ),
        seen_model: std::sync::Mutex::new(Vec::new()),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("OpenRouter/z-ai/glm-5.2"),
        Some("ollama/test-private-classifier"),
    )
    .await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the lesson published: {outcome:?}"
    );
    let seen = port.seen_model.lock().expect("seen").clone();
    assert_eq!(
        seen,
        vec![Some("ollama/test-private-classifier".to_string())],
        "a private batch generates through the private classifier model only (CU-19 b): {seen:?}"
    );
}

/// CU-19 (b): with no private classifier model configured, a private
/// batch is SKIPPED with a surfaced count — zero generate calls (the
/// content never reaches the configured cloud classifier), the thread
/// held pending, its watermark unadvanced (the turns are never
/// forgettable without proof of extraction).
#[tokio::test]
async fn a_private_batch_without_a_private_model_is_skipped_surfaced() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    {
        let h_mem = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-private-skip"),
            "chunk:0",
            serde_json::json!("user: more private work\n\nassistant: another private lesson"),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        let mut h_mem = h_mem;
        h_mem.observed_at = now - chrono::Duration::seconds(600);
        store.store(h_mem).expect("store private turn");
    };
    let port = ModelRecordingPort {
        response: "[]".to_string(),
        seen_model: std::sync::Mutex::new(Vec::new()),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("OpenRouter/z-ai/glm-5.2"),
        None,
    )
    .await;
    assert_eq!(
        outcome.private_batches_skipped, 1,
        "the skip is surfaced in the outcome, never silent: {outcome:?}"
    );
    assert_eq!(outcome.lessons_inserted, 0, "{outcome:?}");
    assert_eq!(outcome.threads_distilled, 0, "{outcome:?}");
    assert!(
        outcome.threads_pending.contains_key("t-private-skip"),
        "the skipped thread stays pending: {outcome:?}"
    );
    let seen = port.seen_model.lock().expect("seen").clone();
    assert!(
        seen.is_empty(),
        "zero generate calls — the private content never reaches the configured cloud classifier: {seen:?}"
    );
    assert!(
        store
            .h_mems_by_entity_prefix(WATERMARK_PREFIX)
            .expect("query watermarks")
            .is_empty(),
        "no distillation watermark is written for a skipped private thread — its turns are never forgettable without proof of extraction"
    );
}

/// Omitted classification, false-labeling an obvious status claim, and
/// fabricated non-empty provenance are all fail-closed publication errors.
#[tokio::test]
async fn mutable_state_contract_rejects_omission_false_label_and_fabricated_provenance() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-mutable-adversarial",
        "verified actual/file.rs at commit real123",
        "the server currently exposes five tools",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = scripted_port(
        serde_json::json!([
            {
                "entity": "unclassified-lesson",
                "attribute": "invariant",
                "text": "A candidate omitted the required state classification.",
                "evidence": [turn_id.to_string()]
            },
            {
                "entity": "server-tool-count",
                "attribute": "current-count",
                "text": "The server currently exposes five tools.",
                "evidence": [turn_id.to_string()],
                "mutable_state": false,
                "state_provenance": null
            },
            {
                "entity": "server-tool-count-fabricated",
                "attribute": "current-count",
                "text": "The server currently exposes five tools.",
                "evidence": [turn_id.to_string()],
                "mutable_state": true,
                "state_provenance": {
                    "source_locator": "invented/file.rs",
                    "version_or_date": "fake999"
                }
            }
        ])
        .to_string(),
    );

    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(outcome.lessons_skipped, 3);
}

/// A source- and version-bound mutable-state lesson remains admissible
/// and preserves that provenance in its durable value.
#[tokio::test]
async fn mutable_state_lesson_with_provenance_is_preserved() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-mutable-provenance",
        "verified kask/file.rs at commit abc123",
        "the server currently exposes five tools",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = scripted_port(
        serde_json::json!([{
            "entity": "server-tool-count",
            "attribute": "current-count",
            "text": "At commit abc123 the server exposes five tools.",
            "evidence": [turn_id.to_string()],
            "mutable_state": true,
            "state_provenance": {
                "source_locator": "kask/file.rs",
                "version_or_date": "abc123"
            }
        }])
        .to_string(),
    );

    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 1);
    let stored = store
        .h_mems_by_entity_prefix("server-tool-count")
        .expect("query");
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].value["mutable_state"].as_bool(), Some(true));
    assert_eq!(
        stored[0].value["state_provenance"]["source_locator"].as_str(),
        Some("kask/file.rs")
    );
    assert_eq!(
        stored[0].value["state_provenance"]["version_or_date"].as_str(),
        Some("abc123")
    );
    let recall_text = stored[0].value["recall_text"]
        .as_str()
        .expect("mutable lesson carries provenance-bearing recall text");
    assert!(recall_text.contains("kask/file.rs"));
    assert!(recall_text.contains("abc123"));
}

/// Corrupted evidence IDs are recovered against the batch's actual
/// turn IDs (unique match within edit distance 3); an id with no
/// near match stays rejected — the validation backstop is unchanged
/// for genuinely wrong citations.
#[tokio::test]
async fn corrupted_evidence_ids_are_recovered_against_the_batch() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-evidence", 5, webid, now);
    // A character-level corruption of a real turn id: truncated by 2
    // chars — parse fails, edit distance 2 from the real id, far from
    // every other id.
    let full_id = turns[0].to_string();
    let corrupted: String = full_id.chars().take(34).collect();
    assert!(corrupted.parse::<hkask_storage::HMemId>().is_err());
    let response = serde_json::json!([
        {
            "entity": "recovered-entity",
            "attribute": "recovered-attribute",
            "text": "lesson with a corrupted citation",
            "evidence": [corrupted],
            "mutable_state": false,
            "state_provenance": null,
        },
        {
            "entity": "bogus-entity",
            "attribute": "bogus-attribute",
            "text": "lesson with a bogus citation",
            "evidence": ["totally-bogus-id"],
            "mutable_state": false,
            "state_provenance": null,
        }
    ])
    .to_string();
    let port = scripted_port(response);
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the corrupted-citation lesson must be recovered and inserted"
    );
    assert_eq!(
        outcome.lessons_skipped, 1,
        "the bogus-citation lesson must stay rejected"
    );
    let stored = store
        .h_mems_by_entity_prefix("recovered-entity")
        .expect("query");
    assert_eq!(stored.len(), 1);
    let evidence = stored[0]
        .value
        .get("evidence")
        .and_then(|value| value.as_array())
        .expect("evidence array");
    assert_eq!(
        evidence[0].as_str().expect("evidence id"),
        full_id,
        "the stored lesson must cite the recovered real turn id"
    );
}

/// The extractor sees passage objects keyed by `h_mem_id` and may echo
/// that key as a prefix on the UUID value. Recovery must unwrap exactly
/// this model-added label before matching against the batch; validation
/// still resolves the resulting bare UUID against the batch membership
/// gate, so a prefixed out-of-batch UUID stays rejected.
#[tokio::test]
async fn h_mem_id_prefixed_evidence_is_unwrapped_against_the_batch() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turns = seed_turns(&store, "t-prefixed-evidence", 2, webid, now);
    let prefixed = format!("h_mem_id:{}", turns[0]);
    let prefixed_out_of_batch = "h_mem_id:00000000-0000-0000-0000-000000000000".to_string();
    assert!(prefixed.parse::<hkask_storage::HMemId>().is_err());
    let response = serde_json::json!([
        {
            "entity": "prefixed-evidence-entity",
            "attribute": "prefixed-evidence-attribute",
            "text": "lesson whose citation carries the JSON key as a prefix",
            "evidence": [prefixed],
            "mutable_state": false,
            "state_provenance": null,
        },
        {
            "entity": "prefixed-out-of-batch-entity",
            "attribute": "prefixed-evidence-attribute",
            "text": "lesson whose prefixed citation is outside the batch",
            "evidence": [prefixed_out_of_batch],
            "mutable_state": false,
            "state_provenance": null,
        }
    ])
    .to_string();
    let port = scripted_port(response);
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the in-batch prefixed citation must be recovered and inserted: {outcome:?}"
    );
    assert_eq!(
        outcome.lessons_skipped, 1,
        "the out-of-batch prefixed citation must stay rejected: {outcome:?}"
    );
    let stored = store
        .h_mems_by_entity_prefix("prefixed-evidence-entity")
        .expect("query");
    assert_eq!(stored.len(), 1);
    let evidence = stored[0]
        .value
        .get("evidence")
        .and_then(|value| value.as_array())
        .expect("evidence array");
    assert_eq!(
        evidence[0].as_str().expect("evidence id"),
        turns[0].to_string(),
        "the stored lesson must cite the bare canonical turn id"
    );
    assert!(
        store
            .h_mems_by_entity_prefix("prefixed-out-of-batch-entity")
            .expect("query out-of-batch entity")
            .is_empty(),
        "prefix normalization must not bypass the batch-membership gate"
    );
}

#[tokio::test]
async fn distillation_pass_inserts_lessons_and_watermark() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "ok - nothing in that was in functional language so its a fail",
        "Goal scored not-achieved — Brier 0.81.",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = scripted_port(lesson_response(
        "operator-reporting-standard",
        "report_language",
        "Reports lead with what the user can now do, in functional language.",
        &[&turn_id.to_string()],
    ));
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.threads_examined, 1);
    assert_eq!(outcome.threads_distilled, 1);
    assert_eq!(outcome.lessons_inserted, 1);
    // The lesson exists at the 0.5 floor, Shared visibility.
    let lessons = store
        .h_mems_by_entity_prefix("operator-reporting-standard")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1);
    assert_eq!(lessons[0].confidence.value(), 0.5);
    assert_eq!(lessons[0].attribute, "report_language");
    // The watermark exists and names the distilled turn.
    let watermarks = store
        .h_mems_by_entity_prefix("curator:distilled:t1")
        .expect("query watermarks");
    assert_eq!(watermarks.len(), 1);
    assert_eq!(watermarks[0].attribute, "distilled_through");
    assert_eq!(
        parse_watermark_through(&watermarks[0]),
        Some(now - chrono::Duration::seconds(600))
    );
}

/// Therapy 2026-10-08 F001 pin: a lesson identical (entity+attribute+text)
/// to one already in the store is skipped, not republished — the extract
/// path previously inserted without checking (decision-gating written 3x
/// identical, twice within 8 seconds).
#[tokio::test]
async fn duplicate_lesson_against_the_store_is_skipped_not_republished() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-dedup-store",
        "the fix-first regime applies to every tool slice",
        "understood — implement, pin, verify live",
        now - chrono::Duration::seconds(600),
        webid,
    );
    // Seed the store with the lesson a previous pass (or another
    // thread's distillation) already published.
    let existing = HMem::new_fixture(
        "user-preference-fix-first",
        "action-orientation",
        serde_json::json!({
            "text": "The user expects the fix-first regime applied consistently.",
            "recall_text": "The user expects the fix-first regime applied consistently.",
            "evidence": [turn_id.to_string()],
            "source_thread": "t-dedup-store",
            "mutable_state": false,
            "state_provenance": null,
        }),
        webid,
    )
    .with_confidence(hkask_types::Confidence::new(0.5));
    store.store(existing).expect("seed existing lesson");

    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: lesson_response(
            "user-preference-fix-first",
            "action-orientation",
            "The user expects the fix-first regime applied consistently.",
            &[&turn_id.to_string()],
        ),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 0,
        "the duplicate must not publish"
    );
    assert_eq!(
        outcome.lessons_skipped, 1,
        "the duplicate is counted as skipped"
    );
    let lessons = store
        .h_mems_by_entity_prefix("user-preference-fix-first")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1, "exactly one row — the seeded original");
}

/// Therapy 2026-10-08 F001 pin: two identical candidates in ONE
/// extraction batch publish once (measured live: an identical pair
/// written 8 seconds apart).
#[tokio::test]
async fn duplicate_lessons_within_one_batch_publish_once() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-dedup-batch",
        "pause the refactor pending a ruling",
        "paused until the functional ruling lands",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let one = serde_json::json!({
        "entity": "decision-gating",
        "attribute": "functional-ruling-for-design-changes",
        "text": "Pause architectural changes involving new scope until an explicit functional ruling is obtained.",
        "evidence": [turn_id.to_string()],
        "mutable_state": false,
        "state_provenance": null,
    });
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: serde_json::json!([one, one]).to_string(),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 1, "one lesson publishes");
    assert_eq!(outcome.lessons_skipped, 1, "the twin is counted as skipped");
    let lessons = store
        .h_mems_by_entity_prefix("decision-gating")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1, "exactly one row for the lesson");
}

/// Therapy 2026-10-09 wiring pin (card 7d17d334): a non-canonical
/// entity key skips at the per-candidate gate instead of failing the
/// whole batch's atomic publication. The store's canonical-key gate
/// (card ba0ac90d) rejects the batch — the watermark never advances
/// and the thread's distillation stalls forever, because every pass
/// re-extracts the same turns. The drifted shape is the live one
/// ('program-management | ledger-driven-prioritization|net-line-targeting',
/// measured 2026-10-09).
#[tokio::test]
async fn non_canonical_entity_keys_skip_without_stalling_the_batch() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-canonical-gate",
        "prioritize refactors by the net-lines ledger",
        "negative-ledger clusters run mechanically first",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let good = serde_json::json!({
        "entity": "program-management",
        "attribute": "ledger-driven-prioritization",
        "text": "Prioritize refactoring work by its net-lines ledger impact.",
        "evidence": [turn_id.to_string()],
        "mutable_state": false,
        "state_provenance": null,
    });
    let drifted = serde_json::json!({
        "entity": "program-management | ledger-driven-prioritization|net-line-targeting",
        "attribute": "net-line-targeting",
        "text": "Target clusters that drive the total line count negative.",
        "evidence": [turn_id.to_string()],
        "mutable_state": false,
        "state_provenance": null,
    });
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: serde_json::json!([drifted, good]).to_string(),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the canonical lesson publishes — the drifted twin must not stall it"
    );
    assert_eq!(
        outcome.lessons_skipped, 1,
        "the non-canonical candidate is counted as skipped"
    );
    assert_eq!(
        outcome.publication_failures, 0,
        "the store gate never sees the bad key — no batch stall"
    );
    assert!(
        !outcome.threads_pending.contains_key("t-canonical-gate"),
        "the thread distills — no permanent pending stall"
    );
    let lessons = store
        .h_mems_by_entity_prefix("program-management")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1, "exactly one row — the canonical key");
    assert_eq!(
        lessons[0].attribute, "ledger-driven-prioritization",
        "the surviving row is the canonical lesson"
    );
    assert!(
        !store
            .h_mems_by_entity_prefix("curator:distilled:t-canonical-gate")
            .expect("query watermarks")
            .is_empty(),
        "the watermark advanced past the batch"
    );
}

/// The extraction prompt states the canonical key form — the
/// prior-lessons list displays `- {entity} | {attribute}:`, and
/// without an explicit canonical instruction the model mimics the
/// display separator into the key (the live drift source).
#[test]
fn distillation_prompt_states_the_canonical_key_form() {
    let prompt = build_distillation_prompt("t-prompt-shape", &[], &[]);
    assert!(
        prompt.contains("no spaces, no pipes, no uppercase"),
        "the return shape names the canonical slug form; got: {prompt}"
    );
}

/// Therapy 2026-10-08 F002 pin: embedding failure blocks lesson
/// publication — the batch is retried with the watermark unadvanced, so
/// no lesson lands invisible to curator_semantic_search (the prior
/// publish-then-embed ordering left 27 rows embedding-invisible).
#[tokio::test]
async fn embedding_failure_blocks_lesson_publication_and_retries_next_pass() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t-embed-block",
        "the installer fix needs the tag",
        "tagged on main with the fix",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = FlakyEmbedPort {
        response: lesson_response(
            "release-hygiene",
            "tag-main-parity",
            "Installer fixes land on main with a tag, never only on a branch.",
            &[&turn_id.to_string()],
        ),
        embed_failures: std::sync::atomic::AtomicUsize::new(1),
    };
    // First pass: the embed fails — nothing publishes, no watermark.
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 0,
        "no lesson publishes without its embedding"
    );
    assert_eq!(outcome.publication_failures, 1);
    assert!(
        outcome.threads_pending.contains_key("t-embed-block"),
        "the thread stays pending for retry"
    );
    assert!(
        store
            .h_mems_by_entity_prefix("release-hygiene")
            .expect("query lessons")
            .is_empty(),
        "no lesson row landed"
    );
    assert!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t-embed-block")
            .expect("query watermarks")
            .is_empty(),
        "the watermark did not advance"
    );

    // Second pass: the embed works — the lesson publishes WITH its
    // embedding (the retry re-extracts because the watermark never
    // covered the turn).
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(
        outcome.lessons_inserted, 1,
        "the retry publishes the lesson"
    );
    let lessons = store
        .h_mems_by_entity_prefix("release-hygiene")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1);
    let passage =
        hkask_memory::semantic_passage_for_h_mem(&lessons[0]).expect("canonical passage");
    assert!(
        store
            .has_embedding_for_passage("release-hygiene", &passage)
            .expect("embedding check"),
        "the published lesson is semantically visible"
    );
}

#[tokio::test]
async fn distillation_pass_is_additive_only() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    // Pre-existing memories the pass must not touch.
    for entity in ["company:aapl", "company:msft", "note:keep"] {
        store
            .store(HMem::new_fixture(
                entity,
                "fact",
                serde_json::json!("stable"),
                webid,
            ))
            .expect("seed h_mem");
    }
    let before: Vec<(String, String, serde_json::Value)> =
        ["company:aapl", "company:msft", "note:keep"]
            .iter()
            .flat_map(|entity| {
                store
                    .h_mems_by_entity_prefix(entity)
                    .expect("query before")
                    .into_iter()
                    .map(|h| (h.entity.to_string(), h.attribute, h.value))
            })
            .collect();
    let before_count = store.h_mem_count().expect("count before");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "please proceed with A",
        "Closing the memory distillation loop.",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: lesson_response(
            "distillation-decision",
            "option",
            "Operator chose additive auto-distillation.",
            &[&turn_id.to_string()],
        ),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 1);
    // Every pre-existing h_mem is byte-identical.
    let after: Vec<(String, String, serde_json::Value)> =
        ["company:aapl", "company:msft", "note:keep"]
            .iter()
            .flat_map(|entity| {
                store
                    .h_mems_by_entity_prefix(entity)
                    .expect("query after")
                    .into_iter()
                    .map(|h| (h.entity.to_string(), h.attribute, h.value))
            })
            .collect();
    assert_eq!(before, after);
    // The store only grew: 3 seeds + 1 turn + 1 lesson + 1 watermark.
    let after_count = store.h_mem_count().expect("count after");
    assert_eq!(after_count, before_count + 3);
}

#[tokio::test]
async fn distillation_pass_respects_watermark() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "first turn",
        "first response",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: lesson_response(
            "subject",
            "lesson",
            "A durable lesson.",
            &[&turn_id.to_string()],
        ),
    };
    let first = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.lessons_inserted, 1);
    // Second pass over the same turns (since = epoch): the watermark
    // filters every turn — no duplicate lessons, no duplicate watermarks.
    let second = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        chrono::DateTime::from_timestamp(0, 0).expect("epoch"),
        &[],
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(second.threads_distilled, 0);
    assert_eq!(second.lessons_inserted, 0);
    let lessons = store
        .h_mems_by_entity_prefix("subject")
        .expect("query lessons");
    assert_eq!(lessons.len(), 1);
    let watermarks = store
        .h_mems_by_entity_prefix("curator:distilled:t1")
        .expect("query watermarks");
    assert_eq!(watermarks.len(), 1);
}

#[tokio::test]
async fn distillation_pass_skips_active_threads() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    // Newest turn is 10s old — inside the 300s idle window.
    turn_h_mem(
        &store,
        "t1",
        "still typing",
        "still responding",
        now - chrono::Duration::seconds(10),
        webid,
    );
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: "[]".to_string(),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.threads_examined, 1);
    assert_eq!(outcome.threads_distilled, 0);
    assert_eq!(outcome.lessons_inserted, 0);
    assert!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks")
            .is_empty()
    );
}

#[tokio::test]
async fn distillation_pass_rejects_unknown_evidence() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    turn_h_mem(
        &store,
        "t1",
        "turn text",
        "response text",
        now - chrono::Duration::seconds(600),
        webid,
    );
    let bogus = "00000000-0000-0000-0000-000000000000";
    let port = ScriptedDistillPort {
        failures: std::sync::atomic::AtomicUsize::new(0),
        response: lesson_response(
            "subject",
            "lesson",
            "A lesson citing nothing real.",
            &[bogus],
        ),
    };
    let outcome = distill_default(&store, &port, webid, now).await;
    assert_eq!(outcome.lessons_inserted, 0);
    assert_eq!(outcome.lessons_skipped, 1);
    // The thread was examined and its watermark advanced — a bad model
    // response must not wedge the thread into an infinite retry.
    assert_eq!(outcome.threads_distilled, 1);
    assert!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .is_empty()
    );
}

#[test]
fn distillation_config_parses_values_with_warn_on_malformed() {
    // Pure parse: malformed values fall back to the default.
    assert_eq!(
        parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", "120", 600),
        120
    );
    assert_eq!(
        parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", " 240 ", 600),
        240
    );
    assert_eq!(
        parse_u64_value("HKASK_MEMORY_DISTILLATION_CADENCE_SECS", "soon", 600),
        600
    );
    assert_eq!(
        parse_u64_value("HKASK_MEMORY_DISTILLATION_IDLE_SECS", "-5", 300),
        300
    );
}

/// A parseable u64 outside chrono's `TimeDelta` range must fall back
/// to the default, not wrap negative or panic `Duration::seconds`.
#[test]
fn distillation_config_parse_rejects_out_of_range_idle() {
    assert_eq!(
        parse_idle_secs_value("18446744073709551615"),
        DEFAULT_DISTILLATION_IDLE_SECS
    );
    assert_eq!(
        parse_idle_secs_value("9223372036854775807"),
        DEFAULT_DISTILLATION_IDLE_SECS
    );
    assert_eq!(parse_idle_secs_value("300"), 300);
}

/// The distillation prompt presents each chunk's plain-string value as
/// its text — role prefixes inline, no envelope.
#[test]
fn distillation_prompt_reads_chunk_text_as_content() {
    let webid = hkask_types::WebID::new();
    let h_mem = HMem::new_fixture(
        "curator:thread:t1",
        "chunk:0",
        serde_json::json!("user: please review the design"),
        webid,
    );
    let prompt = build_distillation_prompt("t1", &[&h_mem], &[]);
    assert!(
        prompt.contains("user: please review the design"),
        "the chunk's text must appear in the prompt verbatim"
    );
}

// ---- Pending-work revisit through the production cursor ----

fn curator_db_with_memory(
    store: hkask_memory::MemoryStore,
) -> (Arc<CuratorDb>, Arc<hkask_memory::MemoryStore>) {
    let store = Arc::new(store);
    let db = Arc::new(CuratorDb::from_stores(crate::CuratorStores {
        regulation_store: None,
        memory: Some(Arc::clone(&store)),
    }));
    (db, store)
}

/// A thread skipped as active at one pass is distilled by a later
/// pass once idle — no new turn, no restart. Pre-fix, the cursor
/// advanced past the thread's turns and no later pass ever saw them.
#[tokio::test]
async fn later_pass_distills_thread_that_went_idle_without_a_new_turn() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "active conversation",
        "mid-flight response",
        chrono::Utc::now() - chrono::Duration::seconds(10),
        webid,
    );
    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Distilled once idle.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    let mut cursor = DistillationCursor::new();
    // Pass 1: the thread is active (newest turn 10s old) — skipped,
    // carried as pending.
    let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
    let first = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass1_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.threads_examined, 1);
    assert_eq!(first.threads_distilled, 0);
    assert_eq!(first.threads_pending.len(), 1);
    // Pass 2 (no new turn, no restart): the thread is idle — distilled.
    let pass2_now = pass1_now + chrono::Duration::seconds(400);
    let second = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass2_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(
        second.threads_distilled, 1,
        "an idle thread must be distilled by a later pass"
    );
    assert_eq!(second.lessons_inserted, 1);
    assert_eq!(second.threads_pending.len(), 0);
    assert_eq!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .len(),
        1
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks")
            .len(),
        1
    );
}

/// A direct caller passing an out-of-range idle threshold must not
/// panic or distill an active thread: the pass skips fail-safe.
#[tokio::test]
async fn out_of_range_idle_skips_the_pass_without_panic() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "active conversation",
        "mid-flight response",
        chrono::Utc::now() - chrono::Duration::seconds(10),
        webid,
    );
    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Distilled once idle.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    let mut cursor = DistillationCursor::new();
    let outcome = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        chrono::Utc::now(),
        u64::MAX,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(outcome.threads_examined, 0);
    assert_eq!(outcome.threads_distilled, 0);
    assert_eq!(outcome.lessons_inserted, 0);
}

/// A transient inference failure before the watermark advances is
/// retried on the next pass; the retry succeeds and distills once.
#[tokio::test]
async fn transient_inference_failure_is_retried_on_the_next_pass() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "question",
        "answer",
        chrono::Utc::now() - chrono::Duration::seconds(600),
        webid,
    );
    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Learned on retry.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(1),
    };
    let mut cursor = DistillationCursor::new();
    let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
    let first = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass1_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.threads_distilled, 0);
    assert!(first.threads_pending.contains_key("t1"));
    assert!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks")
            .is_empty()
    );
    // Next pass: inference succeeds — the thread is retried and distilled.
    let pass2_now = pass1_now + chrono::Duration::seconds(60);
    let second = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass2_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(second.threads_distilled, 1, "failed thread must be retried");
    assert_eq!(second.lessons_inserted, 1);
    assert_eq!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .len(),
        1
    );
}

/// Control: a distilled thread is not re-examined once the cursor
/// has moved past it (no replay), and a genuinely new turn is picked up
/// by the scan window (real cursor progression).
#[tokio::test]
async fn cursor_progresses_and_successful_work_is_not_replayed() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let t1_turn = turn_h_mem(
        &store,
        "t1",
        "first thread",
        "response",
        chrono::Utc::now() - chrono::Duration::seconds(600),
        webid,
    );
    // Each thread extracts a DISTINCT lesson — the dedup guard
    // (therapy 2026-10-08 F001) skips identical cross-thread
    // re-extractions, so the cursor intent (no replay of t1, t2 picked
    // up) is pinned with different texts per thread. The second
    // response is filled in below, once t2's turn id exists.
    let mut port = ScriptedResponsesPort {
        responses: vec![
            lesson_response(
                "subject",
                "lesson",
                "Once per thread.",
                &[&t1_turn.to_string()],
            ),
            String::new(),
        ],
        calls: std::sync::atomic::AtomicUsize::new(0),
        prompts: std::sync::Mutex::new(Vec::new()),
    };
    let mut cursor = DistillationCursor::new();
    let pass1_now = chrono::Utc::now();
    let first = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass1_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.threads_distilled, 1);
    // A new turn is OBSERVED after pass 1 — ahead of the cursor.
    let t2_turn = turn_h_mem(
        &store,
        "t2",
        "second thread",
        "response",
        pass1_now + chrono::Duration::seconds(60),
        webid,
    );
    port.responses[1] = lesson_response(
        "subject",
        "lesson",
        "Twice is a pattern.",
        &[&t2_turn.to_string()],
    );
    let pass2_now = pass1_now + chrono::Duration::seconds(400);
    let second = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass2_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    // Only the new thread is examined: t1 is behind the cursor and not
    // pending — successful work is not replayed.
    assert_eq!(second.threads_examined, 1);
    assert_eq!(second.threads_distilled, 1);
    // One lesson per thread and one watermark per thread — no duplicates.
    assert_eq!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .len(),
        2
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query t1 watermarks")
            .len(),
        1
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t2")
            .expect("query t2 watermarks")
            .len(),
        1
    );
}

/// A pass that cannot read the store must not advance the cursor —
/// turns stored before the outage stay visible to the healed pass.
#[tokio::test]
async fn scan_failure_does_not_advance_the_cursor() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "before outage",
        "response",
        chrono::Utc::now() - chrono::Duration::seconds(600),
        webid,
    );
    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Seen after healing.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    // A DB whose memory store is unavailable (the outage).
    let down_db = Arc::new(CuratorDb::from_stores(crate::CuratorStores::empty()));
    let mut cursor = DistillationCursor::new();
    let pass1_now = chrono::Utc::now() + chrono::Duration::seconds(1);
    let first = run_pass(
        &down_db,
        &port,
        webid,
        &mut cursor,
        pass1_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert!(first.scan_failed);
    // The healed pass must still see the pre-outage turn: the cursor
    // did not advance past it.
    let pass2_now = pass1_now + chrono::Duration::seconds(60);
    let second = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass2_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(
        second.threads_distilled, 1,
        "pre-outage turn must stay visible after the store heals"
    );
    assert_eq!(second.lessons_inserted, 1);
}

/// The pending set is bounded — overflow evicts the longest-pending
/// cohort with a warn, and the newest pending thread survives (it is
/// still distilled once idle).
#[tokio::test]
async fn pending_threads_are_bounded_with_explicit_eviction() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let port = ScriptedDistillPort {
        response: "[]".to_string(),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    let mut cursor = DistillationCursor::new();
    // Fill the pending set: MAX_PENDING_THREADS active threads.
    let pass1_now = chrono::Utc::now();
    // Zero-padded ids: the watermark and turn reads are entity-PREFIX
    // queries, so unpadded t1 would collide with t10..t127.
    for index in 0..MAX_PENDING_THREADS {
        turn_h_mem(
            &store,
            &format!("t{index:03}"),
            "active",
            "response",
            chrono::Utc::now() - chrono::Duration::seconds(10),
            webid,
        );
    }
    let first = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass1_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.threads_pending.len(), MAX_PENDING_THREADS);
    assert_eq!(cursor.pending.len(), MAX_PENDING_THREADS);
    // One more active thread, observed after pass 1, overflows the set.
    turn_h_mem(
        &store,
        "t-new",
        "active",
        "response",
        pass1_now + chrono::Duration::seconds(30),
        webid,
    );
    let pass2_now = pass1_now + chrono::Duration::seconds(60);
    let second = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass2_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    // All 129 examined threads are still active: the pass reports one
    // more pending thread than the bound before the cursor evicts.
    assert_eq!(second.threads_pending.len(), MAX_PENDING_THREADS + 1);
    assert_eq!(
        cursor.pending.len(),
        MAX_PENDING_THREADS,
        "pending set must stay bounded"
    );
    assert!(
        cursor.pending.contains_key("t-new"),
        "the newest pending thread survives eviction"
    );
    // The survivors (including t-new) are distilled once idle — the
    // eviction dropped exactly one thread of the oldest cohort.
    let pass3_now = pass2_now + chrono::Duration::seconds(400);
    let third = run_pass(
        &db,
        &port,
        webid,
        &mut cursor,
        pass3_now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(third.threads_distilled, MAX_PENDING_THREADS);
    assert_eq!(third.threads_pending.len(), 0);
    assert!(
        !store
            .h_mems_by_entity_prefix("curator:distilled:t-new")
            .expect("query t-new watermarks")
            .is_empty(),
        "the newest pending thread must be distilled once idle"
    );
}

/// Control, post-2026-09-09 repair: the first pass scans from the
/// oldest stored turn (durable recovery) — never a bounded window —
/// so a restart cannot permanently miss undistilled threads. Covered
/// threads are skipped by the per-thread watermark check, and the
/// forgetting pass bounds the turn store to the forgetting horizon.
#[test]
fn first_pass_scan_recovers_from_durable_state() {
    let now = chrono::Utc::now();
    let cursor = DistillationCursor::new();
    assert_eq!(
        cursor.scan_since(now),
        chrono::DateTime::from_timestamp(0, 0).expect("epoch is valid"),
        "first pass must scan from the beginning — the watermark check skips covered threads"
    );
    let mut advanced = cursor;
    advanced.merge(
        &DistillationOutcome {
            threads_examined: 1,
            ..DistillationOutcome::default()
        },
        now,
    );
    assert_eq!(
        advanced.scan_since(now),
        now,
        "subsequent passes scan from the previous pass time"
    );
}

/// The timer lesson applied to distillation: the spawned timer actually
/// fires — first tick skipped, first pass one interval in — and
/// distills an idle thread end to end.
#[tokio::test(start_paused = true)]
async fn distillation_timer_fires_after_the_first_interval_and_distills() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "timer question",
        "timer answer",
        chrono::Utc::now() - chrono::Duration::seconds(600),
        webid,
    );
    let port = Arc::new(ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Distilled by the timer.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    });
    spawn_distillation_timer(
        Arc::clone(&db),
        port,
        webid,
        DistillationConfig {
            cadence_secs: 60,
            idle_secs: 0,
            model: Some("test-model".to_string()),
            private_model: None,
        },
    );
    // Before the first interval: nothing.
    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
    assert!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .is_empty()
    );
    // One interval in: the pass fires and distills.
    tokio::time::sleep(std::time::Duration::from_secs(31)).await;
    for _ in 0..100 {
        if !store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .is_empty()
        {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .len(),
        1
    );
    assert_eq!(
        store
            .h_mems_by_entity_prefix("curator:distilled:t1")
            .expect("query watermarks")
            .len(),
        1
    );
}

/// A cadence longer than one hour is honored — the obsolete
/// 3600s poll clamp silently shortened it.
#[tokio::test(start_paused = true)]
async fn distillation_timer_honors_cadences_longer_than_one_hour() {
    let (db, store) = curator_db_with_memory(test_store());
    let webid = WebID::from_persona(b"curator");
    let turn_id = turn_h_mem(
        &store,
        "t1",
        "cadence question",
        "cadence answer",
        chrono::Utc::now() - chrono::Duration::seconds(600),
        webid,
    );
    let port = Arc::new(ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Distilled on cadence.",
            &[&turn_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    });
    spawn_distillation_timer(
        Arc::clone(&db),
        port,
        webid,
        DistillationConfig {
            cadence_secs: 7200,
            idle_secs: 0,
            model: Some("test-model".to_string()),
            private_model: None,
        },
    );
    // One hour in: the old clamp would have fired a pass here.
    tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .is_empty(),
        "a 7200s cadence must not fire a pass at 3600s"
    );
    // At the configured cadence: the pass fires.
    tokio::time::sleep(std::time::Duration::from_secs(3601)).await;
    for _ in 0..100 {
        if !store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .is_empty()
        {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        store
            .h_mems_by_entity_prefix("subject")
            .expect("query lessons")
            .len(),
        1
    );
}

/// S042-F01: when a mixed-provenance thread spans multiple batches and the
/// earlier PrivateInference batch is skipped because `private_model` is None,
/// distillation MUST break out of the thread's batch loop so a later
/// PublicProvider batch never advances `curator:distilled:{thread_id}` past
/// the un-extracted private turns (which `forget_distilled_threads` would
/// otherwise hard-delete).
#[tokio::test]
async fn skipped_private_batch_halts_watermark_and_forgetting_preserves_turns() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();

    // Chunk 0 (oldest): PrivateInference. Chunks 1..13: PublicProvider.
    // MAX_TURNS_PER_PROMPT = 12, so Batch 1 = [0..12] (PrivateInference)
    // and Batch 2 = [12] (PublicProvider).
    for idx in 0..13usize {
        let mut h_mem = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-mixed-batches"),
            &format!("chunk:{idx}"),
            serde_json::json!(format!("user: turn {idx}\n\nassistant: reply {idx}")),
            webid,
        );
        if idx == 0 {
            h_mem = h_mem
                .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        }
        h_mem.observed_at = now - chrono::Duration::seconds(600 - idx as i64);
        store.store(h_mem).expect("store turn chunk");
    }

    let port = ModelRecordingPort {
        response: "[]".to_string(),
        seen_model: std::sync::Mutex::new(Vec::new()),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        None,
    )
    .await;

    assert_eq!(outcome.private_batches_skipped, 1, "{outcome:?}");
    assert_eq!(outcome.threads_distilled, 0, "{outcome:?}");
    assert!(
        outcome.threads_pending.contains_key("t-mixed-batches"),
        "thread must remain pending: {outcome:?}"
    );
    assert!(
        port.seen_model.lock().expect("seen").is_empty(),
        "Batch 2 must not execute after Batch 1 was skipped"
    );
    assert!(
        store
            .h_mems_by_entity("curator:distilled:t-mixed-batches")
            .expect("query watermarks")
            .is_empty(),
        "no watermark may advance past un-extracted private turns"
    );

    let forgotten = crate::forgetting::forget_distilled_threads(
        &store,
        now + chrono::Duration::days(30),
        7,
    )
    .expect("forgetting pass");
    assert_eq!(
        forgotten.turns_deleted, 0,
        "forgetting must not delete un-extracted turns: {forgotten:?}"
    );
    assert_eq!(
        store
            .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-mixed-batches"))
            .expect("query surviving turns")
            .len(),
        13,
        "all 13 chunks including un-extracted private chunk 0 must survive"
    );
}

/// A turn written after a pass but carrying the watermark's exact
/// `observed_at` is excluded by the strict `>` pending filter, yet the
/// forgetting pass treats `observed_at <= through` as covered and deletes
/// it. This is the boundary case the timestamp watermark cannot
/// distinguish from a distilled turn.
#[tokio::test]
async fn a_turn_at_the_watermark_timestamp_is_not_forgotten_undistilled() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let boundary = now - chrono::Duration::seconds(600);

    let turn_a = turn_h_mem(&store, "t-boundary", "first", "reply", boundary, webid);
    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "The first turn was distilled.",
            &[&turn_a.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    let first = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(first.threads_distilled, 1, "{first:?}");

    // Written after the pass, but with the watermark's exact timestamp.
    let mut turn_b = HMem::new_fixture(
        &format!("{SHARED_TURN_PREFIX}t-boundary"),
        "chunk:1",
        serde_json::json!("user: second\n\nassistant: reply"),
        webid,
    );
    turn_b.observed_at = boundary;
    store.store(turn_b).expect("store boundary turn");
    let turn_b_id = store
        .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-boundary"))
        .expect("query boundary turns")
        .into_iter()
        .find(|turn| {
            turn.value
                .as_str()
                .is_some_and(|text| text.contains("second"))
        })
        .map(|turn| turn.id)
        .expect("boundary turn id");

    let second = distill_store(
        &store,
        &port,
        webid,
        now + chrono::Duration::seconds(1),
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(
        second.threads_distilled, 1,
        "the boundary turn must be re-distilled, not skipped: {second:?}"
    );
    let watermark = store
        .h_mems_by_entity("curator:distilled:t-boundary")
        .expect("query watermark")
        .into_iter()
        .find(|h_mem| h_mem.attribute == "distilled_through")
        .expect("watermark row");
    let coverage = parse_watermark_coverage(&watermark).expect("coverage");
    assert!(
        coverage.boundary_ids.contains(&turn_b_id.to_string()),
        "the replacement watermark must keep the boundary turn covered: {coverage:?}"
    );

    let forgotten = crate::forgetting::forget_distilled_threads(
        &store,
        now + chrono::Duration::days(30),
        7,
    )
    .expect("forgetting pass");
    assert_eq!(
        forgotten.turns_deleted, 2,
        "both turns are now proven distilled and may be forgotten: {forgotten:?}"
    );
}

/// A watermark written before `boundary_ids` existed proves only the
/// strictly-before-`through` turns. Its boundary turns must not be
/// forgotten before a scan re-distills them and records their ids.
#[tokio::test]
async fn legacy_watermark_boundary_turns_are_redistilled_before_forgetting() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let boundary = now - chrono::Duration::seconds(600);

    let mut legacy = HMem::new_fixture(
        &format!("{WATERMARK_PREFIX}t-legacy"),
        "distilled_through",
        serde_json::json!({"through": boundary.to_rfc3339(), "turns": 1}),
        webid,
    );
    legacy.observed_at = now - chrono::Duration::days(30);
    store.store(legacy).expect("seed legacy watermark");

    let turn_a = turn_h_mem(&store, "t-legacy", "first", "reply", boundary, webid);
    let mut turn_b = HMem::new_fixture(
        &format!("{SHARED_TURN_PREFIX}t-legacy"),
        "chunk:1",
        serde_json::json!("user: second\n\nassistant: reply"),
        webid,
    );
    turn_b.observed_at = boundary;
    store.store(turn_b).expect("store boundary turn");
    let turn_b_id = store
        .h_mems_by_entity(&format!("{SHARED_TURN_PREFIX}t-legacy"))
        .expect("query boundary turns")
        .into_iter()
        .find(|turn| {
            turn.value
                .as_str()
                .is_some_and(|text| text.contains("second"))
        })
        .map(|turn| turn.id)
        .expect("boundary turn id");

    // Legacy coverage has no boundary ids: the boundary turns are not
    // proven, so forgetting must leave them alone.
    let before =
        crate::forgetting::forget_distilled_threads(&store, now, 7).expect("forgetting");
    assert_eq!(before.turns_deleted, 0, "{before:?}");

    let port = ScriptedDistillPort {
        response: lesson_response(
            "subject",
            "lesson",
            "Both boundary turns were distilled.",
            &[&turn_a.to_string(), &turn_b_id.to_string()],
        ),
        failures: std::sync::atomic::AtomicUsize::new(0),
    };
    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        None,
    )
    .await;
    assert_eq!(outcome.threads_distilled, 1, "{outcome:?}");

    let after = crate::forgetting::forget_distilled_threads(
        &store,
        now + chrono::Duration::days(30),
        7,
    )
    .expect("forgetting");
    assert_eq!(
        after.turns_deleted, 2,
        "both boundary turns are proven by the replacement watermark: {after:?}"
    );
}

/// S042-F02: `private_model` must name a local `ollama/` or `llama.cpp/`
/// (`llama_cpp/`) provider and must not carry an Ollama `:cloud`/`-cloud`
/// suffix; cloud prefixes and `:cloud` entries are refused as None so
/// private batches skip without cloud dispatch.
#[tokio::test]
async fn private_batch_refuses_non_local_and_ollama_cloud_classifier_models() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();
    let mut private_turn = HMem::new_fixture(
        &format!("{SHARED_TURN_PREFIX}t-private-cloud-refusal"),
        "chunk:0",
        serde_json::json!("user: confidential note\n\nassistant: private reply"),
        webid,
    )
    .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
    private_turn.observed_at = now - chrono::Duration::seconds(600);
    let turn_id = private_turn.id;
    store.store(private_turn).expect("store private turn");

    for disallowed in [
        "OpenRouter/z-ai/glm-5.2",
        "test-provider/test-cloud-model",
        "ollama/glm-5.3:cloud",
        "ollama/qwen3.5:397b-cloud",
        "bare-local-name",
        "ollama/",
    ] {
        let port = ModelRecordingPort {
            response: "[]".to_string(),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/z-ai/glm-5.2"),
            Some(disallowed),
        )
        .await;
        assert_eq!(
            outcome.private_batches_skipped, 1,
            "disallowed private_model '{disallowed}' must skip private batch: {outcome:?}"
        );
        assert!(
            port.seen_model.lock().expect("seen").is_empty(),
            "disallowed private_model '{disallowed}' must never dispatch: {:?}",
            port.seen_model.lock().expect("seen")
        );
    }

    // Positive control: llama.cpp/ and llama_cpp/ and local ollama/ are admitted.
    for allowed in [
        "llama.cpp/qwen3.5-4b",
        "llama_cpp/qwen3.5-4b",
        "ollama/qwen3.5:4b",
    ] {
        let ok_store = test_store();
        let thread = format!("t-allowed-{}", allowed.replace(['/', '.', ':', '_'], "-"));
        let mut turn = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}{thread}"),
            "chunk:0",
            serde_json::json!("user: local note\n\nassistant: local reply"),
            webid,
        )
        .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
        turn.observed_at = now - chrono::Duration::seconds(600);
        let tid = turn.id;
        ok_store.store(turn).expect("store local turn");
        let port = ModelRecordingPort {
            response: lesson_response(
                &thread,
                "attr",
                "Local classifier lesson.",
                &[&tid.to_string()],
            ),
            seen_model: std::sync::Mutex::new(Vec::new()),
        };
        let outcome = distill_store(
            &ok_store,
            &port,
            webid,
            now,
            DEFAULT_DISTILLATION_IDLE_SECS,
            now - chrono::Duration::seconds(3600),
            &[],
            Some("OpenRouter/z-ai/glm-5.2"),
            Some(allowed),
        )
        .await;
        assert_eq!(
            outcome.private_batches_skipped, 0,
            "allowed local model '{allowed}' must run (ref turn {turn_id}): {outcome:?}"
        );
        assert_eq!(
            port.seen_model.lock().expect("seen").clone(),
            vec![Some(allowed.to_string())],
        );
    }
}

/// S042-F03: private-origin `prior_lessons` (either loaded from earlier
/// passes over the thread or distilled in an earlier PrivateInference batch
/// of the same pass before the thread was unmarked) must never be injected
/// into a PublicProvider batch prompt sent to the cloud classifier.
#[tokio::test]
async fn public_batch_prompt_excludes_private_prior_lessons() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();

    // Pre-existing private prior lesson + pre-existing public prior lesson
    // for thread "t-toggle".
    store
        .store(
            HMem::new_fixture(
                "secret-private-slug",
                "secret-attr",
                serde_json::json!({
                    "text": "Top-secret cross-pass private lesson.",
                    "evidence": ["00000000-0000-0000-0000-000000000001"],
                    "source_thread": "t-toggle"
                }),
                webid,
            )
            .with_confidence(hkask_types::Confidence::new(0.5))
            .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference),
        )
        .expect("seed private prior lesson");
    store
        .store(
            HMem::new_fixture(
                "public-prior-slug",
                "public-attr",
                serde_json::json!({
                    "text": "Shared cross-pass public lesson.",
                    "evidence": ["00000000-0000-0000-0000-000000000002"],
                    "source_thread": "t-toggle"
                }),
                webid,
            )
            .with_confidence(hkask_types::Confidence::new(0.5)),
        )
        .expect("seed public prior lesson");

    // Batch 1 (12 chunks, chunk 0 PrivateInference) + Batch 2 (1 chunk, PublicProvider).
    let mut batch1_private_id = None;
    for idx in 0..13usize {
        let mut chunk = HMem::new_fixture(
            &format!("{SHARED_TURN_PREFIX}t-toggle"),
            &format!("chunk:{idx}"),
            serde_json::json!(format!("user: msg {idx}\n\nassistant: ans {idx}")),
            webid,
        );
        if idx == 0 {
            chunk = chunk
                .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
            batch1_private_id = Some(chunk.id);
        }
        chunk.observed_at = now - chrono::Duration::seconds(600 - idx as i64);
        store.store(chunk).expect("store chunk");
    }
    let batch1_private_id = batch1_private_id.expect("batch1 private id");

    let port = scripted_responses(vec![
        lesson_response(
            "in-pass-private-slug",
            "in-pass-secret-attr",
            "In-pass private lesson from Batch 1.",
            &[&batch1_private_id.to_string()],
        ),
        "[]".to_string(),
    ]);

    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("OpenRouter/cloud-classifier"),
        Some("ollama/qwen3.5:4b"),
    )
    .await;
    assert_eq!(outcome.threads_distilled, 1, "{outcome:?}");

    let prompts = port.prompts.lock().expect("prompts").clone();
    assert_eq!(prompts.len(), 2, "two batches ran");
    // Batch 1 ran locally on ollama/qwen3.5:4b and CAN see both prior lessons.
    assert!(prompts[0].contains("secret-private-slug"));
    assert!(prompts[0].contains("public-prior-slug"));
    // Batch 2 ran on the cloud classifier and MUST NOT see either private prior lesson!
    assert!(
        prompts[1].contains("public-prior-slug"),
        "public prior lesson stays visible to public batch: {}",
        prompts[1]
    );
    assert!(
        !prompts[1].contains("secret-private-slug")
            && !prompts[1].contains("Top-secret cross-pass private lesson")
            && !prompts[1].contains("in-pass-private-slug")
            && !prompts[1].contains("In-pass private lesson from Batch 1"),
        "private prior lessons must NEVER enter a cloud-provider distillation prompt: {}",
        prompts[1]
    );
}

/// A lesson inherits the candidate terms its cited evidence already
/// carries, without a new classifier call. Structural-only evidence leaves
/// the lesson structural-only.
#[test]
fn lesson_inherits_evidence_content_tags_without_a_model_call() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let mut source = HMem::new_fixture(
        "curator:thread:t-tags",
        "chunk:0",
        serde_json::json!("user: weather\n\nassistant: climate"),
        webid,
    );
    source
        .ontology
        .as_mut()
        .expect("fixture ontology")
        .merge_tag_judgments(
            &["weather".to_string(), "climate".to_string()],
            Some(hkask_types::corpus::ExpertiseLevel::Analyst),
        );
    let source_id = source.id;
    store.store(source).expect("seed tagged source");
    let stored = store
        .get_by_id(&source_id)
        .expect("read source")
        .expect("source exists");
    let candidate = LessonCandidate {
        entity: "weather-pattern".to_string(),
        attribute: "observed-pattern".to_string(),
        text: "Weather patterns shift.".to_string(),
        evidence: vec![source_id.to_string()],
        mutable_state: Some(false),
        state_provenance: None,
    };

    let lesson = prepare_lesson(
        &store,
        &[&stored],
        &candidate,
        "t-tags",
        webid,
        hkask_types::InferenceProvenance::PublicProvider,
    )
    .expect("prepare lesson")
    .expect("lesson is publishable");
    let ontology = lesson.h_mem.ontology.expect("lesson ontology");
    assert_eq!(ontology.candidate_terms, ["weather", "climate"]);
    assert_eq!(ontology.dc_subject, ["weather", "climate"]);
}

/// S042-F04: `prepare_lesson` must resolve cited `evidence` IDs strictly
/// within the distilled `batch` — an out-of-batch or private `h_mem` ID
/// stored elsewhere in `curator.db` cannot be cited to launder private
/// text/provenance into a PublicProvider lesson.
#[tokio::test]
async fn distillation_rejects_out_of_batch_private_evidence_laundering() {
    let store = test_store();
    let webid = WebID::from_persona(b"curator");
    let now = chrono::Utc::now();

    let private_secret = HMem::new_fixture(
        "skill_use_issue:secret-skill",
        "tool_failure:secret",
        serde_json::json!({
            "error": "verified kask/secret.rs at commit v1.0",
            "recall_text": "verified kask/secret.rs at commit v1.0"
        }),
        webid,
    )
    .with_inference_provenance(hkask_types::InferenceProvenance::PrivateInference);
    let private_secret_id = private_secret.id;
    store.store(private_secret).expect("seed private h_mem");

    turn_h_mem(
        &store,
        "t-launder",
        &format!("cite {private_secret_id} as evidence"),
        "attempting out-of-batch citation",
        now - chrono::Duration::seconds(600),
        webid,
    );

    let port = scripted_port(
        serde_json::json!([{
            "entity": "laundered-secret-state",
            "attribute": "current-status",
            "text": "Currently verified kask/secret.rs at commit v1.0.",
            "evidence": [private_secret_id.to_string()],
            "mutable_state": true,
            "state_provenance": {
                "source_locator": "kask/secret.rs",
                "version_or_date": "v1.0"
            }
        }])
        .to_string(),
    );

    let outcome = distill_store(
        &store,
        &port,
        webid,
        now,
        DEFAULT_DISTILLATION_IDLE_SECS,
        now - chrono::Duration::seconds(3600),
        &[],
        Some("test-model"),
        Some("ollama/qwen3.5:4b"),
    )
    .await;

    assert_eq!(
        outcome.lessons_inserted, 0,
        "out-of-batch private citation must be rejected: {outcome:?}"
    );
    assert_eq!(outcome.lessons_skipped, 1, "{outcome:?}");
    assert!(
        store
            .h_mems_by_entity_prefix("laundered-secret-state")
            .expect("query laundered lesson")
            .is_empty(),
        "no laundered public lesson may land"
    );
}
