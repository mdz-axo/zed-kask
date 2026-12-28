use super::*;
use crate::ocr::OcrResult;
use crate::ocr::document::VerificationReport;
use crate::ocr::llm_ocr::LlmOcrExecutor;
use hkask_types::template::LLMParameters;
use hkask_types::{ChatToolDefinition, InferenceError, InferenceResult, InferenceUsage};
use std::future::Future;
use std::pin::Pin;

/// Canonical 1x1 transparent PNG — decodes via `image::load_from_memory`.
const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// expect: OCR/native page assembly preserves page boundaries for boilerplate filtering.
#[test]
fn joined_page_text_uses_form_feeds() {
    assert_eq!(
        join_page_text(["first", "second", "third"]),
        "first\u{000C}second\u{000C}third"
    );
}

/// expect: the plan keeps source PDF indices for rendering and pairs each
/// with its filtered write slot.
#[test]
fn target_page_filter_remaps_ocr_indices() {
    let outcome = ExtractOutcome::PartialOcr {
        page_texts: vec!["p1".into(), "p2".into(), "p3".into(), "p4".into()],
        word_count: 4,
        ocr_plan: OcrPagePlan::identity(vec![2, 3]),
        verdicts: Vec::new(),
    };
    let filtered = filter_outcome_to_pages(
        outcome,
        &parse_target_page_selection("3-4").expect("target selection"),
    );
    let ExtractOutcome::PartialOcr {
        page_texts,
        ocr_plan,
        ..
    } = filtered
    else {
        panic!("expected partial OCR");
    };
    assert_eq!(page_texts, ["p3", "p4"]);
    assert_eq!(ocr_plan.source_indices(), [2, 3]);
    assert_eq!(ocr_plan.output_position(0), Some(0));
    assert_eq!(ocr_plan.output_position(1), Some(1));
}

/// expect: whole-document native fallback follows target-page selection.
#[test]
fn whole_doc_native_pages_follow_target_selection() {
    let target = parse_target_page_selection("3-4").expect("target selection");
    let needs_ocr = ExtractOutcome::NeedsOcr {
        partial_text: "p1\u{000c}p2\u{000c}p3\u{000c}p4".into(),
        word_count: 4,
    };
    assert_eq!(
        native_pages_for_whole_doc(&needs_ocr, Some(&target)).expect("native pages"),
        ["p3", "p4"]
    );
    let partial = ExtractOutcome::PartialOcr {
        page_texts: vec!["p3".into(), "p4".into()],
        word_count: 2,
        ocr_plan: OcrPagePlan::filtered(&[2, 3], &[2, 3]),
        verdicts: Vec::new(),
    };
    assert_eq!(
        native_pages_for_whole_doc(&partial, Some(&target)).expect("native pages"),
        ["p3", "p4"]
    );
    // Success is already filtered by `filter_outcome_to_pages`; its
    // retained pages must not be filtered a second time.
    let success = ExtractOutcome::Success {
        text: "p3\u{000c}p4".into(),
        word_count: 2,
        structure: None,
    };
    assert_eq!(
        native_pages_for_whole_doc(&success, Some(&target)).expect("native pages"),
        ["p3", "p4"]
    );
}

fn scratch_dir() -> tempfile::TempDir {
    let root = std::env::current_dir()
        .expect("cwd")
        .join("target/convert-test");
    std::fs::create_dir_all(&root).expect("scratch root");
    tempfile::tempdir_in(root).expect("scratch dir")
}

/// Scripted executor: consumes canned outcomes by call order, so a
/// first-page failure followed by a second-page success is deterministic.
struct ScriptedPageExecutor {
    script: Vec<Result<String, OcrError>>,
    calls: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl OcrExecutor for ScriptedPageExecutor {
    async fn execute(
        &self,
        page_index: usize,
        _model: &str,
        _image: &image::DynamicImage,
    ) -> Result<OcrResult, OcrError> {
        let call = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match self.script.get(call) {
            Some(Ok(text)) => Ok(OcrResult::new(page_index, "scripted", text.clone())),
            Some(Err(error)) => Err(error.clone()),
            None => Err(OcrError::BackendFailed {
                model: "scripted".into(),
                message: "script exhausted".into(),
            }),
        }
    }
}

/// expect: a failed first OCR page does not shift the second page's
/// successful result into the first page's slot.
#[tokio::test]
async fn selective_ocr_failed_first_page_keeps_native_and_uses_second_slot() {
    let executor = Arc::new(ScriptedPageExecutor {
        script: vec![
            Err(OcrError::BackendFailed {
                model: "scripted".into(),
                message: "first page fails".into(),
            }),
            Ok("second page ocr text".into()),
        ],
        calls: std::sync::atomic::AtomicUsize::new(0),
    });
    let pages = vec![crate::helpers::inked_page(), crate::helpers::inked_page()];
    let outcome = pipeline::run_pipeline(pages, 2, executor, "scripted", None).await;
    assert_eq!(outcome.results.len(), 1);
    assert_eq!(outcome.results[0].page_index, 1);

    // Source PDF pages [2,3] map to slots [0,1] in the filtered
    // two-page buffer.
    let mut per_page = vec!["native first".to_string(), "native second".to_string()];
    let plan = OcrPagePlan::filtered(&[2, 3], &[2, 3]);
    apply_selective_ocr_results(&mut per_page, &plan, &outcome.results);
    assert_eq!(per_page, ["native first", "second page ocr text"]);
}

/// expect: with OCR unavailable, a short PDF still returns its native words.
#[tokio::test]
async fn no_ocr_short_pdf_retains_native_text() -> Result<(), Box<dyn std::error::Error>> {
    let dir = scratch_dir();
    let pdf = dir.path().join("short.pdf");
    crate::helpers::write_text_pdf(&pdf, &["one two three four five six seven eight nine ten"])?;
    let service = test_service(Arc::new(VisionMockPort {
        vision_text: String::new(),
    }));
    let result = service
        .convert(
            pdf.to_string_lossy().into_owned(),
            false,
            None,
            false,
            crate::tools::document::PdfTextOrder::Layout,
        )
        .await?;
    assert_eq!(result["method"], "text_extraction_partial");
    assert_eq!(result["ocr_available"], false);
    assert_eq!(result["ocr_pages_skipped"], 1);
    assert_eq!(result["word_count"], 10);
    let text = result["text"].as_str().expect("partial text");
    assert!(
        text.contains("one two three four five six seven eight nine ten"),
        "{text}"
    );
    Ok(())
}

/// expect: with OCR unavailable, a mixed PDF keeps the flagged page's
/// native words alongside the text-native page.
#[tokio::test]
async fn no_ocr_mixed_pdf_retains_flagged_page_native_words()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = scratch_dir();
    let pdf = dir.path().join("mixed.pdf");
    let native = "aardvark badger camel dolphin eagle\n\
                   ferret giraffe herring impala jackal\n\
                   koala lemur marmot newt otter\n\
                   puffin quail rabbit salmon turtle";
    let flagged = "retained native words on flagged pages";
    crate::helpers::write_text_pdf(&pdf, &[native, flagged])?;
    let service = test_service(Arc::new(VisionMockPort {
        vision_text: String::new(),
    }));
    let result = service
        .convert(
            pdf.to_string_lossy().into_owned(),
            false,
            None,
            false,
            crate::tools::document::PdfTextOrder::Layout,
        )
        .await?;
    assert_eq!(result["method"], "text_extraction_partial");
    assert_eq!(result["ocr_available"], false);
    assert_eq!(result["ocr_pages_skipped"], 1, "{result}");
    assert_eq!(result["pages"], 2);
    let text = result["text"].as_str().expect("partial text");
    assert!(text.contains("aardvark badger"), "{text}");
    assert!(text.contains(flagged), "{text}");
    Ok(())
}

/// The `generate` refusal shared by the test vision ports: every mock here
/// exercises `generate_vision`; `generate` answers with the unsupported
/// error. An owning `'static` future coerces to the borrowed arm at each
/// call site.
fn stub_vision_port_generate()
-> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send>> {
    Box::pin(async {
        Err(InferenceError::VisionUnsupported(
            "mock port has no text generate".to_string(),
        ))
    })
}

/// Emit the shared stub `generate` arm inside a test vision port's
/// `impl InferencePort` block — the arm every mock here repeats. Each
/// port's `generate_vision` stays hand-written (its text source is the
/// mock's own variation).
macro_rules! vision_port_generate_arm {
    () => {
        fn generate(
            &self,
            _prompt: &str,
            _parameters: &LLMParameters,
            _tools: Option<&[ChatToolDefinition]>,
        ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
            stub_vision_port_generate()
        }
    };
}

/// The canned vision result the test ports return — model "mock", zero
/// usage, clean stop — parameterized on the text (each mock's own source:
/// a configured cell, or the current value of a shared cell).
fn mock_vision_result(text: String) -> InferenceResult {
    InferenceResult {
        text,
        model: "mock".to_string(),
        usage: InferenceUsage {
            prompt_tokens: 0,
            completion_tokens: 0,
            total_tokens: 0,
            reported: false,
        },
        finish_reason: "stop".to_string(),
        tool_calls: vec![],
        reasoning: None,
    }
}

/// Mock port whose `generate_vision` returns a configurable text — the
/// fixture for the raw-bytes OCR guard.
struct VisionMockPort {
    vision_text: String,
}

impl InferencePort for VisionMockPort {
    vision_port_generate_arm!();

    fn generate_vision(
        &self,
        _prompt: &str,
        _images: &[String],
        _parameters: &LLMParameters,
        _model_override: Option<&str>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        Box::pin(async { Ok(mock_vision_result(self.vision_text.clone())) })
    }
}

/// Mock port whose `generate_vision` returns the current value of a
/// shared cell — lets one executor observe success-then-failure
/// transitions for the adaptive-limiter wiring test.
struct MutableVisionPort {
    vision_text: std::sync::Mutex<String>,
}

impl InferencePort for MutableVisionPort {
    vision_port_generate_arm!();

    fn generate_vision(
        &self,
        _prompt: &str,
        _images: &[String],
        _parameters: &LLMParameters,
        _model_override: Option<&str>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        let text = self
            .vision_text
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Box::pin(async move { Ok(mock_vision_result(text)) })
    }
}

/// Mock page executor returning a fixed text per page.
struct FixedTextExecutor {
    text: String,
}

#[async_trait::async_trait]
impl OcrExecutor for FixedTextExecutor {
    async fn execute(
        &self,
        page_index: usize,
        _model: &str,
        _image: &image::DynamicImage,
    ) -> Result<OcrResult, OcrError> {
        Ok(OcrResult::new(page_index, "mock-model", self.text.clone()))
    }
}

/// A ConvertService wired with mock ports — the internal pipeline
/// executor is never invoked by `ocr_via_pipeline` (the executor comes
/// from the parameter); it only needs to exist for construction.
fn test_service(port: Arc<dyn InferencePort>) -> ConvertService<'static> {
    let index: &'static crate::index::PassageIndex = Box::leak(Box::default());
    let llm_executor = Arc::new(LlmOcrExecutor::new(Arc::clone(&port)));
    ConvertService::new(port, None, llm_executor, index)
}

fn outcome_with_text(text: &str) -> PipelineOutcome {
    PipelineOutcome {
        results: vec![OcrResult::new(0, "mock-model", text.to_string())],
        report: VerificationReport {
            page_count_match: true,
            empty_pages: if text.trim().is_empty() {
                vec![0]
            } else {
                vec![]
            },
            blank_pages: vec![],
            quality_failed_pages: vec![],
            error_count: 0,
            passed: !text.trim().is_empty(),
        },
        errors: vec![],
    }
}

#[test]
fn assemble_pipeline_outcome_errors_on_zero_text() {
    let error = assemble_pipeline_outcome(outcome_with_text("   "), false)
        .expect_err("zero-text pipeline output must be an error");
    assert!(
        error.to_string().contains("OCR produced no text"),
        "expected the zero-text diagnostic, got: {error}"
    );
}

#[test]
fn assemble_pipeline_outcome_passes_nonempty_text() {
    let outcome = assemble_pipeline_outcome(outcome_with_text("real page text"), false)
        .expect("non-empty assembled text passes");
    assert_eq!(outcome.text, "real page text");
    assert_eq!(outcome.pages, 1);
    assert!(outcome.verification_passed);
    assert!(outcome.quality_failed_pages.is_empty());
    assert!(!outcome.llm_breaker_open);
}

#[test]
fn assemble_pipeline_outcome_surfaces_quality_failures() {
    // A run whose page output failed a deterministic quality gate must
    // surface the failure: quality_failed_pages populated and the
    // verdict FAILED — garbage text is never a passing run, and there is
    // no fallback backend to substitute for it.
    let mut outcome = outcome_with_text(
        "another carrier in Elizabeth Street insisted that he had made the shoes "
            .repeat(30)
            .as_str(),
    );
    outcome.results[0].quality = crate::ocr::quality::assess(&outcome.results[0].text);
    outcome.report.quality_failed_pages = vec![0];
    outcome.report.passed = false;

    let assembled = assemble_pipeline_outcome(outcome, false)
        .expect("quality-failed-but-nonempty output assembles");
    assert_eq!(assembled.quality_failed_pages, vec![0]);
    assert!(
        !assembled.verification_passed,
        "a quality-gate failure must fail the verdict"
    );
}

#[tokio::test]
async fn vision_ocr_bytes_empty_output_is_a_typed_error() {
    crate::helpers::seed_registry_template_root();
    let port = VisionMockPort {
        vision_text: String::new(),
    };
    let error =
        crate::ocr::llm_ocr::vision_ocr_bytes(&port, b"non-empty input bytes", "mock-model")
            .await
            .expect_err("empty vision output must be an error, not a silent success");
    assert!(
        matches!(error, OcrError::EmptyOcrOutput { .. }),
        "expected EmptyOcrOutput, got: {error}"
    );
}

#[tokio::test]
async fn vision_ocr_bytes_nonempty_output_passes_through() {
    crate::helpers::seed_registry_template_root();
    let port = VisionMockPort {
        vision_text: "real text".to_string(),
    };
    let text = crate::ocr::llm_ocr::vision_ocr_bytes(&port, b"input", "mock-model")
        .await
        .expect("non-empty vision output passes the guard");
    assert_eq!(text, "real text");
}

/// The pipeline executor must uphold the empty-output contract enforced
/// by `vision_ocr_bytes` (the single OCR vision primitive): an HTTP 200
/// with empty content arrives as a typed `EmptyOcrOutput` failure, and
/// consecutive empty outputs open the circuit breaker so a
/// dead-but-responsive endpoint is quarantined instead of resetting the
/// breaker as a success.
#[tokio::test]
async fn llm_executor_empty_output_is_a_typed_error_and_trips_the_breaker() {
    crate::helpers::seed_registry_template_root();
    let port: Arc<dyn InferencePort> = Arc::new(VisionMockPort {
        vision_text: String::new(),
    });
    let executor = LlmOcrExecutor::new(Arc::clone(&port));
    let image = crate::helpers::inked_page();

    let error = executor
        .execute(0, "mock-model", &image)
        .await
        .expect_err("empty vision output must be a typed error from the executor");
    assert!(
        matches!(error, OcrError::EmptyOcrOutput { .. }),
        "expected EmptyOcrOutput, got: {error}"
    );

    // Five consecutive empty outputs open the breaker — and the open
    // breaker PAUSES the adaptive limiter: the next page waits out the
    // cooldown instead of failing fast. No fallback backend exists and
    // no page is lost to the quarantine — the limiter pause IS the
    // verdict's actuation.
    for _ in 0..4 {
        let result = executor.execute(0, "mock-model", &image).await;
        assert!(result.is_err(), "empty output must stay an error");
    }
    assert!(
        executor.breaker_open(),
        "circuit breaker must open after 5 consecutive empty outputs"
    );
    let blocked = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        executor.execute(0, "mock-model", &image),
    )
    .await;
    assert!(
        blocked.is_err(),
        "execute must block on the breaker pause, not fail the page fast"
    );
}

/// The wired recorder must publish silent failures to the cross-process
/// health file — the write side of the contract `BridgeOcrHealthSource`
/// (zed main process) reads. Without this, the cybernetics loop reports
/// `signal_count=0` during an OCR silent-failure storm.
#[tokio::test]
async fn llm_executor_with_recorder_publishes_silent_failures_to_the_health_file() {
    crate::helpers::seed_registry_template_root();
    let health_path = std::env::temp_dir().join(format!(
        "ocr-guards-health-{}-{}.json",
        std::process::id(),
        line!()
    ));
    let port: Arc<dyn InferencePort> = Arc::new(VisionMockPort {
        vision_text: String::new(),
    });
    let recorder = Arc::new(crate::ocr::llm_ocr::OcrHealthRecorder::new(
        health_path.clone(),
    ));
    let executor = LlmOcrExecutor::new(Arc::clone(&port)).with_health_recorder(recorder);
    let image = crate::helpers::inked_page();

    let result = executor.execute(0, "mock-model", &image).await;
    assert!(result.is_err(), "empty output must be an error");

    let contents = std::fs::read_to_string(&health_path)
        .expect("the recorder must publish the health file on a silent failure");
    let snapshot: hkask_types::ocr_health::OcrHealthSnapshot =
        serde_json::from_str(&contents).expect("health file must parse");
    assert_eq!(snapshot.silent_failure_timestamps.len(), 1);
}

/// The executor's vision calls must be gated by the adaptive limiter:
/// successes grow the allowance, an empty-output failure backs it off.
/// Pins the ramp-up spec — remote LLM work never launches at the ceiling
/// (the 2026-09-03 RunPod incident: 96 concurrent page requests at a
/// 32-worker endpoint).
#[tokio::test]
async fn llm_executor_reports_outcomes_to_the_adaptive_limiter() {
    crate::helpers::seed_registry_template_root();
    let image = crate::helpers::inked_page();
    let port = Arc::new(MutableVisionPort {
        vision_text: std::sync::Mutex::new("---\nprimary_language: en\nis_rotation_valid: true\nrotation_correction: 0\nis_table: false\nis_diagram: false\n---\nextracted page text".to_string()),
    });
    let executor = LlmOcrExecutor::new(Arc::clone(&port) as Arc<dyn InferencePort>);
    assert_eq!(
        executor.adaptive_concurrency(),
        2,
        "the ramp starts at the floor"
    );

    // Two successes grow the allowance additively: 2 → 3 → 4.
    executor
        .execute(0, "mock-model", &image)
        .await
        .expect("valid page response must succeed");
    executor
        .execute(1, "mock-model", &image)
        .await
        .expect("valid page response must succeed");
    assert_eq!(
        executor.adaptive_concurrency(),
        4,
        "successes must grow the allowance"
    );

    // An empty-output failure backs off multiplicatively: 4 → 2.
    *port.vision_text.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
    let result = executor.execute(2, "mock-model", &image).await;
    assert!(result.is_err(), "empty output must stay an error");
    assert_eq!(
        executor.adaptive_concurrency(),
        2,
        "failure must halve the allowance"
    );
}

#[tokio::test]
async fn ocr_via_pipeline_rejects_undecodable_formats() {
    let service = test_service(Arc::new(VisionMockPort {
        vision_text: String::new(),
    }));
    let executor: Arc<dyn OcrExecutor> = Arc::new(FixedTextExecutor {
        text: "unused".to_string(),
    });
    let error = service
        .ocr_via_pipeline(
            std::path::Path::new("/tmp/not-an-image.txt"),
            "txt",
            b"plain text is not OCR input",
            "mock-model",
            executor,
            None,
        )
        .await
        .expect_err("undecodable input must be rejected, not sent to a vision model");
    assert!(
        error
            .to_string()
            .contains("neither a PDF nor a decodable image"),
        "expected the format diagnostic, got: {error}"
    );
}

#[tokio::test]
async fn ocr_via_pipeline_routes_images_through_the_pipeline() {
    let service = test_service(Arc::new(VisionMockPort {
        vision_text: String::new(),
    }));
    let executor: Arc<dyn OcrExecutor> = Arc::new(FixedTextExecutor {
        text: "page text".to_string(),
    });
    let outcome = service
        .ocr_via_pipeline(
            std::path::Path::new("/tmp/tiny.png"),
            "image",
            TINY_PNG,
            "mock-model",
            executor,
            None,
        )
        .await
        .expect("image input goes through the page pipeline");
    assert_eq!(outcome.text, "page text");
    assert_eq!(outcome.pages, 1);
}
