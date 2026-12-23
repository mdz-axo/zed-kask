//! Shared tagged-chunk reading for the QA services.

use hkask_mcp_server::server::McpToolError;
use hkask_types::corpus::TaggedChunk;

use crate::read_jsonl_lenient;

/// Read tagged chunks from a JSONL file. Malformed lines are dropped and
/// the dropped count is returned so callers can surface the degradation.
/// Sanitizes control characters from PDF extraction in the text field.
pub(crate) fn read_tagged_chunks(path: &str) -> Result<(Vec<TaggedChunk>, usize), McpToolError> {
    let (mut chunks, dropped) = read_jsonl_lenient::<TaggedChunk>(path, "tagged_jsonl")?;
    for chunk in &mut chunks {
        chunk.text = hkask_memory::text_chunking::sanitize_text(&chunk.text);
        if chunk
            .source_span
            .is_some_and(|span| !span.matches_chunk(&chunk.text))
        {
            tracing::warn!(
                target: "hkask.mcp.docproc.tagged_chunks",
                entity_ref = %chunk.entity_ref,
                "source_span is inconsistent with sanitized chunk text; clearing provenance"
            );
            chunk.source_span = None;
        }
    }
    Ok((chunks, dropped))
}
