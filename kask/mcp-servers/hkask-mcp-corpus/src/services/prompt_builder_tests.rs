//! Public-tool oracles for compact prepared QA requests.
use crate::CorpusServer;
use crate::services::qa_adjudication::{
    ReviewedLevelDecision, ReviewedPassageDecision, ReviewedQaAdjudication,
};
use crate::services::qa_pipeline::{PreparedQaPrompt, render_disposition_plan_messages};
use crate::tools::corpus::BuildPromptsRequest as ToolRequest;
use crate::tools::corpus::QaType;
use hkask_types::corpus::{ClassificationOutcome, TaggedChunk};
use rmcp::handler::server::wrapper::Parameters;
use serde_json::json;
use std::{path::Path, sync::Arc};

const PASSPHRASE: &str = crate::helpers::TEST_PASSPHRASE;

fn server() -> CorpusServer {
    crate::helpers::corpus_test_server(Arc::new(crate::helpers::NoInference(
        "prompt building must not invoke a model",
    )))
}

fn fixture() -> anyhow::Result<tempfile::TempDir> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/qa-context-tests");
    std::fs::create_dir_all(&root)?;
    Ok(tempfile::tempdir_in(root)?)
}

fn chunk(reference: &str, source: &str) -> TaggedChunk {
    let canonical = hkask_bridge_ontology::term_resolution::canonicalize_terms(["quantity"]);
    TaggedChunk {
        entity_ref: format!("corpus:test:{reference}"),
        source: source.into(),
        text: format!("Original passage {reference}."),
        classification: ClassificationOutcome::Classified {
            ontology_protocol: hkask_bridge_ontology::term_resolution::TERM_RESOLUTION_PROTOCOL
                .to_string(),
        },
        candidate_terms: canonical.candidate_terms,
        ontology_tags: canonical.ontology_tags,
        concepts: canonical.concepts,
        ..Default::default()
    }
}

fn seed(directory: &Path, chunks: &[TaggedChunk]) -> anyhow::Result<()> {
    let store = crate::helpers::open_memory_store(
        &hkask_storage::DatabaseRegistry::new(),
        directory
            .join("memory.db")
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("path"))?,
        PASSPHRASE,
    )?;
    for chunk in chunks {
        store.store(
            hkask_storage::HMem::new_fixture(
                &chunk.entity_ref,
                "text",
                json!(chunk.text),
                hkask_types::WebID::new(),
            )
            .with_ontology(hkask_types::HMemOntology::state(
                hkask_bridge_ontology::dc_bibo::DOCUMENT,
                chunk.concepts.clone(),
                &chunk.source,
            )),
        )?;
        let mut vector = vec![0.0; hkask_storage::embedding_dim()];
        *vector
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("empty dimension"))? = 1.0;
        store.store_embedding(
            &chunk.entity_ref,
            &vector,
            "offline-vector",
            Some(&chunk.text),
        )?;
    }
    Ok(())
}

fn request(directory: &Path, name: &str, chunks: &[TaggedChunk]) -> anyhow::Result<ToolRequest> {
    let input = directory.join(format!("{name}.jsonl"));
    std::fs::write(
        &input,
        chunks
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()?
            .join("\n"),
    )?;
    Ok(ToolRequest {
        tagged_jsonl: input.to_string_lossy().into(),
        output: directory
            .join(format!("{name}-prompts.jsonl"))
            .to_string_lossy()
            .into(),
        db_path: None,
        prefix: Some("corpus:test:".into()),
        context_k: 0,
        qa_pairs_per_chunk: 2,
        type_distribution: "1,1,1,1,1".into(),
        max_pairs: 0,
    })
}

async fn build(
    server: &CorpusServer,
    request: ToolRequest,
) -> anyhow::Result<(serde_json::Value, Vec<PreparedQaPrompt>)> {
    let output = request.output.clone();
    let summary = server.corpus_build_prompts(Parameters(request)).await?;
    let summary = hkask_types::tool_response::unwrap_tool_envelope(serde_json::from_str(&summary)?);
    let prompts = std::fs::read_to_string(output)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    Ok((summary, prompts))
}

/// expect: Malformed tagged lines are counted in the summary, never dropped silently.
#[tokio::test]
async fn malformed_tagged_rows_are_counted_not_silent() -> anyhow::Result<()> {
    let directory = fixture()?;
    let server = server();
    let req = request(directory.path(), "dropped", &[chunk("a", "book-a")])?;
    std::fs::write(
        &req.tagged_jsonl,
        format!(
            "{existing}\nnot json\n",
            existing = std::fs::read_to_string(&req.tagged_jsonl)?
        ),
    )?;
    let (summary, prompts) = build(&server, req).await?;
    assert_eq!(summary["dropped_malformed_rows"], 1);
    assert_eq!(summary["total_chunks"], 1);
    assert_eq!(prompts.len(), 1);
    Ok(())
}

/// expect: One compact request per chunk carries two Bloom levels, the
/// type rotation covers every level across chunks, and local model messages
/// never contain canonical source identities.
#[tokio::test]
async fn split_builds_keep_chunk_identity_and_primary_only_needs_no_db() -> anyhow::Result<()> {
    let directory = fixture()?;
    let chunks = [
        chunk("a", "book-a"),
        chunk("b", "book-a"),
        chunk("c", "book-a"),
        chunk("d", "book-b"),
    ];
    let server = server();
    let (summary, all) = build(&server, request(directory.path(), "all", &chunks)?).await?;
    assert_eq!(summary["prompts_written"], 4);
    assert_eq!(summary["pairs_requested"], 8);
    assert_eq!(summary["context_scope"], "primary_only");
    assert_eq!(summary["stored_passages"], 0);

    let mut split = Vec::new();
    for (index, chunk) in chunks.iter().rev().enumerate() {
        split.extend(
            build(
                &server,
                request(
                    directory.path(),
                    &format!("split-{index}"),
                    std::slice::from_ref(chunk),
                )?,
            )
            .await?
            .1,
        );
    }
    let by_id = |rows: Vec<PreparedQaPrompt>| {
        rows.into_iter()
            .map(|row| (row.prompt_id.clone(), row))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let all_by_id = by_id(all);
    let split_by_id = by_id(split);
    let chunk_refs = |rows: &std::collections::BTreeMap<String, PreparedQaPrompt>| {
        rows.values()
            .map(|prompt| prompt.primary().chunk_ref.clone())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(chunk_refs(&all_by_id), chunk_refs(&split_by_id));
    let levels = all_by_id
        .values()
        .flat_map(|prompt| prompt.qa_types.iter().map(QaType::as_str))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        levels,
        ["analyze", "conceptual", "create", "evaluate", "factual"]
            .into_iter()
            .collect(),
        "the rotation must reach every level across chunks"
    );
    for prompt in all_by_id.values() {
        assert_eq!(prompt.qa_types.len(), 2);
        assert_eq!(prompt.passages.len(), 1);
        let reviewed = ReviewedQaAdjudication::from_decisions(
            ReviewedPassageDecision::Admit,
            prompt
                .qa_types
                .iter()
                .map(|qa_type| ReviewedLevelDecision::Generate {
                    relation: (qa_type == &QaType::Conceptual).then(|| "mechanism".to_string()),
                })
                .collect(),
        );
        let rendered = render_disposition_plan_messages(prompt, &reviewed)?;
        let messages = rendered
            .iter()
            .map(|message| message.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(messages.contains("e0"));
        assert!(!messages.contains(&prompt.primary().chunk_ref));
        assert!(!messages.contains(&prompt.primary().source));
    }
    Ok(())
}

/// expect: Context neighbors come only from the primary passage's embedding
/// model; a partial model migration cannot mix vector spaces.
#[tokio::test]
async fn context_excludes_embeddings_from_a_different_model() -> anyhow::Result<()> {
    let directory = fixture()?;
    let chunks = [chunk("a", "book-a"), chunk("b", "book-a")];
    let db_path = directory.path().join("memory.db");
    {
        let store = crate::helpers::open_memory_store(
            &hkask_storage::DatabaseRegistry::new(),
            db_path.to_str().ok_or_else(|| anyhow::anyhow!("path"))?,
            PASSPHRASE,
        )?;
        for (chunk, model) in chunks.iter().zip(["model-a", "model-b"]) {
            store.store(
                hkask_storage::HMem::new_fixture(
                    &chunk.entity_ref,
                    "text",
                    json!(chunk.text),
                    hkask_types::WebID::new(),
                )
                .with_ontology(hkask_types::HMemOntology::state(
                    hkask_bridge_ontology::dc_bibo::DOCUMENT,
                    chunk.concepts.clone(),
                    &chunk.source,
                )),
            )?;
            let mut vector = vec![0.0; hkask_storage::embedding_dim()];
            *vector
                .first_mut()
                .ok_or_else(|| anyhow::anyhow!("empty dimension"))? = 1.0;
            store.store_embedding(&chunk.entity_ref, &vector, model, Some(&chunk.text))?;
        }
        // Drop the writer so the read-only open sees a checkpointed DB.
    }

    let mut req = request(directory.path(), "ctx", &chunks)?;
    req.db_path = Some(db_path.to_string_lossy().into());
    req.context_k = 1;
    let (_, prompts) = build(&server(), req).await?;
    assert_eq!(prompts.len(), 2);
    for prompt in &prompts {
        assert_eq!(
            prompt.passages.len(),
            1,
            "cross-model neighbor must be excluded"
        );
    }
    Ok(())
}

/// expect: Failed, stale, inconsistent, or duplicate tagged rows are rejected
/// before any compact request file is written.
#[tokio::test]
async fn invalid_tagged_inputs_are_rejected_before_output() -> anyhow::Result<()> {
    let directory = fixture()?;
    let server = server();
    for outcome in [
        ClassificationOutcome::Unverified,
        ClassificationOutcome::Failed {
            reason: "injected classifier error".into(),
        },
    ] {
        let mut rejected = chunk("bad", "book-a");
        rejected.classification = outcome;
        let req = request(
            directory.path(),
            "invalid",
            &[chunk("a", "book-a"), rejected],
        )?;
        let output = req.output.clone();
        let error = server
            .corpus_build_prompts(Parameters(req))
            .await
            .expect_err("status must fail");
        assert!(error.to_string().contains("not reconciled"));
        assert!(!Path::new(&output).exists());
    }
    let mut inconsistent = chunk("bad-canonical", "book-a");
    inconsistent.ontology_tags.clear();
    let req = request(
        directory.path(),
        "inconsistent",
        &[chunk("a", "book-a"), inconsistent],
    )?;
    assert!(
        server
            .corpus_build_prompts(Parameters(req))
            .await
            .expect_err("derived fields must reconcile")
            .to_string()
            .contains("not reconciled")
    );

    let duplicate = chunk("a", "book-a");
    let req = request(
        directory.path(),
        "duplicate",
        &[duplicate.clone(), duplicate],
    )?;
    assert!(
        server
            .corpus_build_prompts(Parameters(req))
            .await
            .expect_err("duplicate must fail")
            .to_string()
            .contains("Duplicate chunk_ref")
    );
    Ok(())
}

/// expect: KNN context remains explicit and requires valid DB configuration;
/// primary-only preparation never reads the DB.
#[tokio::test]
async fn context_requires_db_and_preserves_local_identity_mapping() -> anyhow::Result<()> {
    let directory = fixture()?;
    let server = server();
    let chunks = [chunk("a", "book-a"), chunk("b", "book-a")];

    let mut missing = request(directory.path(), "missing-db", &chunks)?;
    missing.context_k = 1;
    assert!(
        server
            .corpus_build_prompts(Parameters(missing))
            .await
            .expect_err("context needs DB")
            .to_string()
            .contains("db_path")
    );

    seed(directory.path(), &chunks)?;
    let mut contextual = request(directory.path(), "context", &chunks[..1])?;
    contextual.context_k = 1;
    contextual.db_path = Some(directory.path().join("memory.db").to_string_lossy().into());
    let (summary, prompts) = build(&server, contextual).await?;
    assert_eq!(summary["context_scope"], "complete_source");
    assert_eq!(prompts[0].passages.len(), 2);
    assert_eq!(prompts[0].passages[0].local_id, "p0");
    assert_eq!(prompts[0].passages[1].local_id, "p1");
    assert_eq!(prompts[0].passages[1].chunk_ref, chunks[1].entity_ref);
    Ok(())
}

/// expect: S039-F03 — KNN neighbor selection never admits Brave-derived passages into QA context.
#[tokio::test]
async fn context_excludes_brave_derived_neighbors() -> anyhow::Result<()> {
    let directory = fixture()?;
    let server = server();
    let primary = chunk("a", "book-a");
    let mut brave_neighbor = chunk("b", "book-a");
    brave_neighbor.origin_provider = Some("brave".into());
    let clean_neighbor = chunk("c", "book-a");
    let chunks = [primary, brave_neighbor, clean_neighbor];

    seed(directory.path(), &chunks)?;
    let mut contextual = request(directory.path(), "brave-ctx", &chunks)?;
    contextual.context_k = 2;
    contextual.db_path = Some(directory.path().join("memory.db").to_string_lossy().into());
    let (summary, prompts) = build(&server, contextual).await?;
    assert_eq!(summary["brave_excluded"], 1);
    assert_eq!(prompts.len(), 2);
    for prompt in &prompts {
        assert!(
            prompt
                .passages
                .iter()
                .all(|p| p.chunk_ref != "corpus:test:b"),
            "Brave-derived passage must never appear in neighbor context: {prompt:?}"
        );
    }
    Ok(())
}

/// expect: a per-chunk QA count above the documented cap is refused before
/// any prompt allocation, not turned into a caller-sized Vec.
#[tokio::test]
async fn build_prompts_rejects_qa_pairs_per_chunk_above_the_cap() -> anyhow::Result<()> {
    let directory = fixture()?;
    let chunks = vec![chunk("a", "book-a")];
    let mut request = request(directory.path(), "too-many-pairs", &chunks)?;
    request.qa_pairs_per_chunk = crate::services::prompt_builder::MAX_QA_PAIRS_PER_CHUNK + 1;
    let error = server()
        .corpus_build_prompts(Parameters(request))
        .await
        .expect_err("an over-cap qa_pairs_per_chunk must be refused");
    assert!(
        error.message.contains("qa_pairs_per_chunk"),
        "refusal names the field: {error:?}"
    );
    Ok(())
}

/// The cap itself is a valid request; max_pairs still bounds the output.
#[tokio::test]
async fn build_prompts_accepts_qa_pairs_per_chunk_at_the_cap() -> anyhow::Result<()> {
    let directory = fixture()?;
    let chunks = vec![chunk("a", "book-a")];
    let mut request = request(directory.path(), "at-cap", &chunks)?;
    request.qa_pairs_per_chunk = crate::services::prompt_builder::MAX_QA_PAIRS_PER_CHUNK;
    request.max_pairs = 1;
    let (_summary, prompts) = build(&server(), request).await?;
    assert_eq!(prompts.len(), 1);
    Ok(())
}

/// expect: a caller-chosen context_k above the cap is refused before any
/// neighbor selection, not turned into a caller-sized allocation.
#[tokio::test]
async fn build_prompts_rejects_context_k_above_the_cap() -> anyhow::Result<()> {
    let directory = fixture()?;
    let chunks = vec![chunk("a", "book-a")];
    let mut request = request(directory.path(), "too-many-context", &chunks)?;
    request.context_k = crate::services::prompt_builder::MAX_CONTEXT_K + 1;
    let error = server()
        .corpus_build_prompts(Parameters(request))
        .await
        .expect_err("an over-cap context_k must be refused");
    assert!(error.message.contains("context_k"), "{error:?}");
    Ok(())
}

/// expect: a neighbor whose text would exceed the per-chunk byte budget is
/// excluded before cloning, and the summary reports the truncation.
#[tokio::test]
async fn context_byte_budget_truncates_neighbors_and_reports() -> anyhow::Result<()> {
    let directory = fixture()?;
    let server = server();
    let primary = chunk("a", "book-a");
    let mut oversized = chunk("b", "book-a");
    oversized.text = "x".repeat(crate::services::prompt_builder::MAX_CONTEXT_BYTES_PER_CHUNK + 1);
    let chunks = [primary, oversized];
    seed(directory.path(), &chunks)?;

    let mut contextual = request(directory.path(), "byte-budget", &chunks)?;
    contextual.context_k = 1;
    contextual.db_path = Some(directory.path().join("memory.db").to_string_lossy().into());
    let (summary, prompts) = build(&server, contextual).await?;

    assert_eq!(summary["context_truncated"], true);
    let primary_prompt = prompts
        .iter()
        .find(|prompt| {
            prompt
                .passages
                .first()
                .is_some_and(|passage| passage.chunk_ref == chunks[0].entity_ref)
        })
        .expect("primary prompt");
    assert_eq!(
        primary_prompt.passages.len(),
        1,
        "the oversized neighbor must be excluded before cloning"
    );
    Ok(())
}
