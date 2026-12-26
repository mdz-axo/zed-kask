//! Approved slice2 contracts at the public corpus_chunk boundary; no inference or production state.
use super::ChunkRequest;
use crate::CorpusServer;
use rmcp::handler::server::wrapper::Parameters;
use serde_json::{Value, json};
use std::sync::Arc;

fn server() -> CorpusServer {
    crate::helpers::corpus_test_server(Arc::new(crate::helpers::NoInference(
        "chunk fixtures must not invoke inference",
    )))
}

fn fixture() -> anyhow::Result<tempfile::TempDir> {
    // Keep contained scratch files out of the editor's source-tree watch set.
    let root = std::env::current_dir()?.join("target/chunk-test");
    std::fs::create_dir_all(&root)?;
    Ok(tempfile::tempdir_in(root)?)
}

fn request(patch: Value) -> anyhow::Result<ChunkRequest> {
    let mut value = json!({"text":"one two three four five six seven eight nine ten",
        "entity_ref_prefix":"chunk-fixture", "index":false});
    for (key, item) in patch.as_object().expect("request object") {
        value[key] = item.clone();
    }
    Ok(serde_json::from_value(value)?)
}

async fn run(server: &CorpusServer, patch: Value) -> anyhow::Result<Value> {
    let result = server.corpus_chunk(Parameters(request(patch)?)).await?;
    Ok(hkask_types::tool_response::unwrap_tool_envelope(
        serde_json::from_str(&result)?,
    ))
}

#[tokio::test]
async fn single_tier_response_labels_untrusted_document_text() -> anyhow::Result<()> {
    let result = run(&server(), json!({})).await?;
    assert_eq!(
        result["content_trust"].as_str(),
        Some(crate::tools::storage::CONTENT_TRUST)
    );
    Ok(())
}

#[tokio::test]
async fn multi_tier_response_labels_untrusted_document_text() -> anyhow::Result<()> {
    let result = run(&server(), json!({"multi_tier":true})).await?;
    assert_eq!(
        result["content_trust"].as_str(),
        Some(crate::tools::storage::CONTENT_TRUST)
    );
    Ok(())
}

/// expect: [P4] Invalid effective budgets fail before reading, writing, or choosing any chunk mode.
#[tokio::test]
async fn rejects_nonprogress_budgets_before_branches() -> anyhow::Result<()> {
    let server = server();
    for mode in [
        json!({}),
        json!({"text":null,"path":"missing.txt"}),
        json!({"text":null,"input_dir":"missing-dir","output":"missing-output.jsonl"}),
        json!({"multi_tier":true}),
    ] {
        for field in [
            "max_tokens",
            "coarse_max_tokens",
            "medium_max_tokens",
            "fine_max_tokens",
        ] {
            for bad in [0, 1] {
                let mut patch = mode.clone();
                patch[field] = json!(bad);
                let error = server
                    .corpus_chunk(Parameters(request(patch)?))
                    .await
                    .expect_err("bad budget");
                assert!(
                    error.to_string().contains("tokens"),
                    "{field}={bad}: {error}"
                );
            }
        }
        for overlap in [1, 16, 17, usize::MAX] {
            let mut patch = mode.clone();
            patch["max_tokens"] = json!(16);
            patch["overlap_tokens"] = json!(overlap);
            let error = server
                .corpus_chunk(Parameters(request(patch)?))
                .await
                .expect_err("bad overlap");
            assert!(error.to_string().contains("overlap"), "{error}");
        }
    }
    Ok(())
}

fn reconstruct(passages: &[Value], overlap: usize, max_words: usize) -> String {
    let mut all: Vec<String> = Vec::new();
    for (index, row) in passages.iter().enumerate() {
        let words: Vec<_> = row["text"]
            .as_str()
            .expect("passage text")
            .split_whitespace()
            .collect();
        assert!(words.len() <= max_words, "word budget exceeded");
        let repeated = if index == 0 { 0 } else { overlap };
        assert!(
            words.len() > repeated,
            "every passage contributes new source words"
        );
        if repeated > 0 {
            assert_eq!(&all[all.len() - repeated..], &words[..repeated]);
        }
        all.extend(words[repeated..].iter().map(|word| (*word).to_owned()));
    }
    all.join(" ")
}

/// expect: [P3] Repeated context is real, all Unicode/escaped source words reconstruct in order, and IDs are unique.
#[tokio::test]
async fn explicit_overlap_reconstructs_with_word_bounds() -> anyhow::Result<()> {
    let server = server();
    let text = (0..120)
        .map(|n| format!("λ{n} \"quoted{n}\" path\\{n} sentence{n}."))
        .collect::<Vec<_>>()
        .join("\n\n");
    for max_tokens in [8, 16, 32] {
        for overlap_tokens in [2, 4, max_tokens - 1] {
            let result = run(
                &server,
                json!({"text":text, "max_tokens":max_tokens,
                "overlap_tokens":overlap_tokens}),
            )
            .await?;
            let passages = result["passages"].as_array().expect("passages");
            let words = crate::tokens_to_words(max_tokens);
            let overlap = crate::tokens_to_words(overlap_tokens);
            assert_eq!(
                reconstruct(passages, overlap, words),
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            );
            let refs: std::collections::HashSet<_> = passages
                .iter()
                .map(|row| row["entity_ref"].as_str().expect("ref"))
                .collect();
            assert_eq!(refs.len(), passages.len());
        }
    }
    let minimal = run(&server, json!({"max_tokens":2,"overlap_tokens":0})).await?;
    assert_eq!(minimal["total_passages"], 10);
    Ok(())
}

/// expect: every MCP passage carries additive offsets that independently reconstruct its text from the normalized source.
#[tokio::test]
async fn source_spans_reconstruct_normalized_passages() -> anyhow::Result<()> {
    let server = server();
    let text = "The archive is a dataset. λ evidence stays grounded. The archive is useful.";
    let result = run(
        &server,
        json!({"text":text,"max_tokens":8,"overlap_tokens":2}),
    )
    .await?;
    let max_words = crate::tokens_to_words(8);
    let normalized = hkask_memory::text_chunking::normalize_chunk_words(text, max_words, ".!? ");
    let passages = result["passages"].as_array().expect("passages");
    assert!(passages.len() > 1, "fixture must exercise overlap");
    for row in passages {
        assert!(
            row.get("source_span").is_some(),
            "source_span missing: {row}"
        );
        let span = &row["source_span"];
        let start_byte = usize::try_from(span["start_byte"].as_u64().expect("start_byte"))?;
        let end_byte = usize::try_from(span["end_byte"].as_u64().expect("end_byte"))?;
        let start_word = usize::try_from(span["start_word"].as_u64().expect("start_word"))?;
        let end_word = usize::try_from(span["end_word"].as_u64().expect("end_word"))?;
        let passage = row["text"].as_str().expect("passage text");
        assert_eq!(normalized.get(start_byte..end_byte), Some(passage));
        assert_eq!(end_word - start_word, passage.split_whitespace().count());
    }
    Ok(())
}

/// expect: [P3] Explicit overlap applies to each requested tier rather than being silently ignored.
#[tokio::test]
async fn overlap_applies_to_all_tiers() -> anyhow::Result<()> {
    let server = server();
    let text = (0..100)
        .map(|n| format!("word{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    let result = run(
        &server,
        json!({"text":text,"multi_tier":true,"overlap_tokens":4,
        "coarse_max_tokens":32,"medium_max_tokens":16,"fine_max_tokens":8}),
    )
    .await?;
    for (tier, tokens) in [("coarse", 32), ("medium", 16), ("fine", 8)] {
        assert_eq!(
            reconstruct(
                result[tier].as_array().expect("tier"),
                3,
                crate::tokens_to_words(tokens)
            ),
            text
        );
    }
    Ok(())
}

/// expect: [P3] Punctuation-distinct filenames get distinct stable refs; JSONL preserves original source names and text.
#[tokio::test]
async fn directory_source_ids_are_injective_and_stable() -> anyhow::Result<()> {
    let dir = fixture()?;
    let server = server();
    let names = ["a.b.txt", "a_b.txt", "a%2eb.txt", "λ\".txt"];
    for name in names {
        std::fs::write(
            dir.path().join(name),
            "alpha βeta \"quote\" back\\slash one two three four five six",
        )?;
    }
    let output = dir.path().join("chunks.jsonl");
    let patch = json!({"text":null,"input_dir":dir.path(),"output":output,"max_tokens":8,"overlap_tokens":2});
    let first = run(&server, patch.clone()).await?;
    let original = std::fs::read_to_string(&output)?;
    run(&server, patch).await?;
    assert_eq!(std::fs::read_to_string(&output)?, original);
    let rows: Vec<Value> = original
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let refs: std::collections::HashSet<_> = rows
        .iter()
        .map(|row| row["entity_ref"].as_str().expect("ref"))
        .collect();
    assert_eq!(refs.len(), rows.len());
    assert_eq!(first["total_documents"], names.len());
    for name in names {
        let passages: Vec<_> = rows
            .iter()
            .filter(|row| row["source"] == name)
            .cloned()
            .collect();
        assert!(!passages.is_empty());
        assert_eq!(
            reconstruct(&passages, 1, 6),
            std::fs::read_to_string(dir.path().join(name))?
        );
    }
    Ok(())
}

/// expect: [P4] Every discovered txt symlink is contained before reading; broken links and invalid UTF-8 are visible errors.
#[cfg(unix)]
#[tokio::test]
async fn directory_rejects_escaping_and_broken_children() -> anyhow::Result<()> {
    let dir = fixture()?;
    let outside = tempfile::tempdir()?;
    let server = server();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "outside fixture must never be consumed")?;
    let link = dir.path().join("escape.txt");
    std::os::unix::fs::symlink(&secret, &link)?;
    let output = dir.path().join("chunks.jsonl");
    std::fs::write(&output, "existing output")?;
    let patch = json!({"text":null,"input_dir":dir.path(),"output":output});
    let error = run(&server, patch.clone())
        .await
        .expect_err("escape rejected");
    assert!(error.to_string().contains("outside"), "{error}");
    assert_eq!(std::fs::read_to_string(&output)?, "existing output");
    std::fs::remove_file(&secret)?;
    assert!(
        run(&server, patch.clone()).await.is_err(),
        "broken txt link must not be silently skipped"
    );
    std::fs::remove_file(&link)?;
    std::fs::write(dir.path().join("invalid.txt"), [0xff, 0xfe])?;
    assert!(
        run(&server, patch).await.is_err(),
        "invalid UTF-8 must be surfaced"
    );
    Ok(())
}

/// expect: [P3] File-path mode preserves original source provenance and never aliases punctuation variants, in any tier mode.
#[tokio::test]
async fn file_sources_keep_provenance_and_distinct_refs() -> anyhow::Result<()> {
    let dir = fixture()?;
    let server = server();
    let text = "one two three four five six seven eight nine ten eleven twelve";
    for name in ["a.b.txt", "a_b.txt"] {
        std::fs::write(dir.path().join(name), text)?;
    }
    for multi_tier in [false, true] {
        let mut refs = std::collections::HashSet::new();
        for name in ["a.b.txt", "a_b.txt"] {
            let source = dir.path().join(name);
            let patch = json!({"text":null,"path":source,"multi_tier":multi_tier,"max_tokens":8,
                "overlap_tokens":2,"coarse_max_tokens":8,"medium_max_tokens":8,"fine_max_tokens":8});
            let first = run(&server, patch.clone()).await?;
            assert_eq!(first["source"], source.to_str().expect("UTF-8 fixture"));
            assert_eq!(
                first["content_trust"].as_str(),
                Some(crate::tools::storage::CONTENT_TRUST)
            );
            assert_eq!(first, run(&server, patch).await?);
            for field in if multi_tier {
                &["coarse", "medium", "fine"][..]
            } else {
                &["passages"][..]
            } {
                let rows = first[field].as_array().expect("passages");
                assert_eq!(reconstruct(rows, 1, 6), text);
                for row in rows {
                    assert!(refs.insert(row["entity_ref"].as_str().expect("ref").to_owned()));
                }
            }
        }
    }
    Ok(())
}

/// expect: [P3] Structured documents retain heading-only sections as source content, with or without requested overlap.
#[tokio::test]
async fn structured_source_retains_heading_only_sections() -> anyhow::Result<()> {
    use std::io::Write;
    let dir = fixture()?;
    let path = dir.path().join("headings.docx");
    let content_types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#;
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#;
    let document_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Second</w:t></w:r></w:p>
    <w:p><w:r><w:t>one two three four five six seven eight nine ten</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Last</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
    {
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path)?);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, content) in [
            ("[Content_Types].xml", content_types),
            ("_rels/.rels", root_rels),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document_xml),
        ] {
            writer.start_file(name, options)?;
            writer.write_all(content.as_bytes())?;
        }
        writer.finish()?;
    }
    for overlap in [None, Some(0), Some(2)] {
        let result = run(
            &server(),
            json!({"text":null,"path":path,"max_tokens":128,"overlap_tokens":overlap}),
        )
        .await?;
        let reconstructed = reconstruct(
            result["passages"].as_array().expect("passages"),
            crate::tokens_to_words(overlap.unwrap_or(64)),
            crate::tokens_to_words(128),
        );
        let expected = "# First # Second one two three four five six seven eight nine ten # Last";
        assert_eq!(reconstructed, expected);
    }
    Ok(())
}

/// expect: [P3] Omission means the documented 64-token repeated context, identically in every mode; zero disables repetition without changing the engine.
#[tokio::test]
async fn omitted_overlap_uses_current_default_in_every_mode() -> anyhow::Result<()> {
    let text = (0..1000)
        .map(|n| format!("word{n}"))
        .collect::<Vec<_>>()
        .join(" ");
    let server = server();
    for multi_tier in [false, true] {
        let base = json!({"text":text,"multi_tier":multi_tier});
        let omitted = run(&server, base.clone()).await?;
        let mut explicit = base.clone();
        explicit["overlap_tokens"] = json!(64);
        assert_eq!(omitted, run(&server, explicit).await?);
        assert_eq!(omitted["overlap_tokens"], 64);
        assert_eq!(omitted["overlap_words"], 48);
        let mut zero = base;
        zero["overlap_tokens"] = json!(0);
        let zero = run(&server, zero).await?;
        let fields = if multi_tier {
            vec![("coarse", 2048), ("medium", 512), ("fine", 128)]
        } else {
            vec![("passages", crate::HkaskSettings::load().chunk_max_tokens())]
        };
        for (field, tokens) in fields {
            assert_eq!(
                reconstruct(
                    omitted[field].as_array().expect("passages"),
                    48,
                    crate::tokens_to_words(tokens)
                ),
                text
            );
            assert_eq!(
                reconstruct(
                    zero[field].as_array().expect("passages"),
                    0,
                    crate::tokens_to_words(tokens)
                ),
                text
            );
        }
    }
    let dir = fixture()?;
    std::fs::write(dir.path().join("source.txt"), &text)?;
    let output = dir.path().join("chunks.jsonl");
    let base = json!({"text":null,"input_dir":dir.path(),"output":output});
    let omitted = run(&server, base.clone()).await?;
    let first = std::fs::read_to_string(&output)?;
    let mut explicit = base;
    explicit["overlap_tokens"] = json!(64);
    assert_eq!(omitted, run(&server, explicit).await?);
    assert_eq!(first, std::fs::read_to_string(output)?);
    let rows: Vec<Value> = first
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    assert_eq!(
        reconstruct(
            &rows,
            48,
            crate::tokens_to_words(crate::HkaskSettings::load().chunk_max_tokens())
        ),
        text
    );
    let schema = serde_json::to_value(schemars::schema_for!(ChunkRequest))?;
    assert_eq!(schema["properties"]["overlap_tokens"]["default"], 64);
    // The default is real overlap, so a smaller effective budget must fail,
    // not silently lower the overlap or switch to a different algorithm.
    for mode in [
        json!({"max_tokens":64}),
        json!({"multi_tier":true,"fine_max_tokens":65}),
    ] {
        let error = run(&server, mode)
            .await
            .expect_err("default overlap cannot advance");
        assert!(error.to_string().contains("overlap"));
    }
    Ok(())
}

/// expect: [P4] Invalid input cannot replace existing output or leave temporary artifacts behind.
#[tokio::test]
async fn directory_failure_preserves_output_and_cleans_temporary_files() -> anyhow::Result<()> {
    let dir = fixture()?;
    std::fs::write(dir.path().join("valid.txt"), "a valid source")?;
    std::fs::write(dir.path().join("invalid.txt"), [0xff])?;
    let output = dir.path().join("chunks.jsonl");
    std::fs::write(&output, "original output")?;
    let before: std::collections::HashSet<_> = std::fs::read_dir(dir.path())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    let patch = json!({"text":null,"input_dir":dir.path(),"output":output});
    assert!(run(&server(), patch).await.is_err());
    let after: std::collections::HashSet<_> = std::fs::read_dir(dir.path())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    assert_eq!(before, after);
    assert_eq!(std::fs::read_to_string(output)?, "original output");
    Ok(())
}

/// expect: [P3] The existing extracted-book directory path accepts text above 32 MiB without a new generic cap.
#[tokio::test]
async fn directory_preserves_large_book_policy() -> anyhow::Result<()> {
    let dir = fixture()?;
    let text = format!("{} end", "λ".repeat(17 * 1024 * 1024));
    std::fs::write(dir.path().join("large.txt"), &text)?;
    let output = dir.path().join("chunks.jsonl");
    let result = run(
        &server(),
        json!({"text":null,"input_dir":dir.path(),"output":output,"overlap_tokens":0}),
    )
    .await?;
    assert_eq!(result["total_documents"], 1);
    let chunk_count = result["total_chunks"].as_u64().unwrap_or(0);
    assert!(chunk_count >= 1, "expected at least 1 chunk, got {result}");
    let raw = std::fs::read_to_string(output)?;
    let mut reconstructed = String::with_capacity(text.len());
    for line in raw.lines().filter(|l| !l.trim().is_empty()) {
        let row: Value = serde_json::from_str(line)?;
        for token in row["text"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing text"))?
            .split_whitespace()
        {
            if token == "end" {
                reconstructed.push(' ');
            }
            reconstructed.push_str(token);
        }
    }
    assert_eq!(reconstructed, text);
    Ok(())
}
