//! Shared utilities used across corpus tool modules.

use crate::{HkaskSettings, json};
use hkask_mcp_server::server::McpToolError;
use hkask_memory::text_chunking::TextChunk;
use hkask_types::template::LLMParameters;
use serde::de::DeserializeOwned;

/// Parameters for deterministic structured extraction and tagging.
///
/// The explicit fields are the shared assertion/tagging profile; `Default`
/// supplies only the unset seed, system prompt, and timeout hint.
pub(crate) fn structured_generation_parameters() -> LLMParameters {
    LLMParameters {
        temperature: 0.1,
        top_p: 0.95,
        frequency_penalty: 0.0,
        presence_penalty: 0.0,
        top_k: 0,
        min_p: 0.0,
        typical_p: 0.0,
        thinking_allowed: false,
        ..Default::default()
    }
}

/// Classify a `MemoryStoreError` from a memory-DB operation into the
/// appropriate `McpToolError` kind.
pub(crate) use hkask_mcp_server::server::map_memory_store_error;

use hkask_mcp_server::server::map_io_error;

/// Shared reader for the `{stem}.origin.json` provenance sidecar, used by
/// the chunker (provenance stamping). Single enforcement point so the
/// sidecar contract cannot drift.
///
/// `None` = absent (NotFound). Everything else — symlink, unreadable file,
/// non-UTF-8, malformed JSON, non-object root — fails closed as `Err`, so
/// corrupted Brave provenance never degrades to `None` in either caller.
pub(crate) fn read_origin_sidecar_object(
    sidecar: &std::path::Path,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, McpToolError> {
    match std::fs::symlink_metadata(sidecar) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(map_io_error(
                e,
                &format!("Failed to inspect origin sidecar '{}'", sidecar.display()),
            ));
        }
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(McpToolError::invalid_argument(format!(
                "Origin sidecar '{}' must not be a symlink",
                sidecar.display()
            )));
        }
        Ok(_) => {}
    }
    let sidecar_str = sidecar
        .to_str()
        .ok_or_else(|| McpToolError::invalid_argument("origin sidecar path is not valid UTF-8"))?;
    let text = read_text_capped(sidecar_str, "origin sidecar")?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        McpToolError::invalid_argument(format!(
            "Malformed origin sidecar '{}': {error}",
            sidecar.display()
        ))
    })?;
    let obj = value.as_object().cloned().ok_or_else(|| {
        McpToolError::invalid_argument(format!(
            "Malformed origin sidecar '{}': root must be a JSON object",
            sidecar.display()
        ))
    })?;
    Ok(Some(obj))
}

// ── Corpus DB passphrase ───────────────────────────────────────────────────

/// Default passphrase for the corpus memory DB.
///
/// Resolves `HKASK_DB_PASSPHRASE` via a 2-tier chain:
/// 1. `ctx.credentials` (governed launch injection via `build_mcp_server_env`)
///    — captured at server construction into [`CORPUS_DB_PASSPHRASE`] by
///    [`set_corpus_db_passphrase`].
/// 2. `resolve_credential("HKASK_DB_PASSPHRASE")` (env var → `hkask-keystore`
///    keychain `kask://credentials/hkask_db_passphrase`).
///
/// Returns an empty string when the credential is unset in all tiers.
/// `Database::open` rejects empty passphrases with a clear error
/// ("Passphrase cannot be empty"), so tools that use this default will fail
/// with an actionable message rather than silently encrypting the DB with a
/// publicly-known hardcoded passphrase. Production must set
/// `HKASK_DB_PASSPHRASE` (keychain-provisioned, delivered via the registry
/// `credentials` allowlist under governed launch).
///
/// The `OnceLock` is acceptable here because there is exactly one corpus
/// server per process (MCP servers run as child processes). Tests seed it
/// with the canonical test value via `seed_test_passphrase` — the same
/// seam a governed launch uses — so handler-level tests resolve the
/// passphrase the way production does.
static CORPUS_DB_PASSPHRASE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// Initialize the process-wide corpus DB passphrase from `ctx.credentials`.
///
/// Called once from the `run_server` closure after resolving the passphrase
/// via `hkask_mcp_server::resolve_db_passphrase`. Pass `None` when resolution
/// failed (tools will then fall back to env/keychain per call). Idempotent —
/// the first call wins; subsequent calls are no-ops (the `OnceLock` is set
/// once at construction and never changed).
pub(crate) fn set_corpus_db_passphrase(passphrase: Option<String>) {
    if CORPUS_DB_PASSPHRASE.set(passphrase).is_err() {
        tracing::warn!(
            target: "hkask.mcp.corpus",
            "set_corpus_db_passphrase: hook already set — second wiring attempt \
             dropped. The previously-wired passphrase remains active."
        );
    }
}

/// Resolve the corpus DB passphrase: construction-time `ctx.credentials`
/// capture first, then env → keychain per call. Fail-closed — a failed
/// resolution (or an empty one) is `permission_denied` naming the env var
/// (the `.rules` missing-credential pattern); this function never returns
/// an empty string. An empty passphrase must NOT be passed to a DB open
/// call — it would silently create an unencrypted DB (`open_memory_store`
/// enforces the same rule at the open boundary for internal callers).
pub(crate) fn resolve_corpus_passphrase() -> Result<String, McpToolError> {
    if let Some(resolved) = CORPUS_DB_PASSPHRASE
        .get()
        .and_then(Option::as_deref)
        .filter(|passphrase| !passphrase.is_empty())
    {
        return Ok(resolved.to_owned());
    }
    match hkask_mcp_server::resolve_credential("HKASK_DB_PASSPHRASE") {
        Ok(passphrase) if !passphrase.is_empty() => Ok(passphrase),
        Ok(_) => Err(passphrase_unavailable()),
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.corpus",
                %error,
                "HKASK_DB_PASSPHRASE resolution failed — corpus DB access is permission_denied"
            );
            Err(passphrase_unavailable())
        }
    }
}

/// The fail-closed credential error for corpus DB access. Names the env var
/// so the operator can distinguish "not configured" from "configured but
/// broken"; kask never falls back to opening a SQLCipher DB with an empty
/// key.
fn passphrase_unavailable() -> McpToolError {
    McpToolError::permission_denied(
        "HKASK_DB_PASSPHRASE not configured — set it via the keychain \
         (kask://credentials/hkask_db_passphrase) or environment variable; \
         kask never opens a SQLCipher DB with an empty key",
    )
}

/// Resolve a caller-supplied `db_path` that a tool opens read-write, under
/// write containment (CWE-73). Every SQLCipher open writes beside the
/// database (a maintenance lock, WAL sidecars) and the creating tools
/// (`corpus_embed`, `corpus_extract_assertions`, `corpus_ingest_qa`) make
/// the file itself, so an uncontained `db_path` is an arbitrary-location
/// write. The database need not exist yet. Returns the canonical path the
/// open must use.
pub(crate) fn contained_db(db_path: &str) -> Result<String, McpToolError> {
    Ok(crate::path_safety::contain_for_write(db_path)?
        .to_string_lossy()
        .into_owned())
}

/// [`contained_db`] for the tools that never create a database (centroid,
/// compose, rewrite, dedup, consolidate, inventory, purge): a contained
/// path naming no file is `not_found` before any SQLCipher open, which
/// creates-if-missing (a typo'd path otherwise leaves a stray empty DB and
/// surfaces as a misleading "No embeddings found", or as a silent
/// zero-purged no-op for `corpus_purge_qa`).
pub(crate) fn existing_db(db_path: &str) -> Result<String, McpToolError> {
    let resolved = contained_db(db_path)?;
    hkask_mcp_server::ensure_existing_file(&resolved, "embedding database")?;
    Ok(resolved)
}

/// Resolve a caller-supplied path that is only read and may be absent,
/// under read containment. An existing path resolves through the read
/// roots; an absent one resolves through the write roots so the caller
/// can answer `not_found`. A path outside every root gets the same
/// refusal whether or not it exists — no existence oracle.
pub(crate) fn contained_for_read_or_absent(path: &str) -> Result<std::path::PathBuf, McpToolError> {
    crate::path_safety::contain_for_read(path)
        .or_else(|_| crate::path_safety::contain_for_write(path))
}

/// Refuse an escaping `output` before the work that produces it. The tools
/// that write their result last (tagging, consolidation, dedup, prompt
/// building, QA ingestion) would otherwise spend the whole run — model
/// calls included — and only then fail to write.
pub(crate) fn check_output(output: &str) -> Result<(), McpToolError> {
    crate::path_safety::contain_for_write(output).map(|_| ())
}

/// The read-only twin of [`existing_db`] for the opens that never write
/// (`corpus_query`'s durable search, `corpus_build_prompts` context).
pub(crate) fn existing_db_read_only(db_path: &str) -> Result<String, McpToolError> {
    let resolved = contained_for_read_or_absent(db_path)?;
    hkask_mcp_server::ensure_existing_file(&resolved, "embedding database")?;
    Ok(resolved.to_string_lossy().into_owned())
}

/// The refusal a model-using tool gives when its model setting is unset:
/// `permission_denied` naming the setting and the variable that carries it.
fn no_model_configured(role: &str, setting: &str, env_var: &str) -> McpToolError {
    McpToolError::permission_denied(format!(
        "no {role} model configured — set {setting} (injected as {env_var}); \
         kask never falls back to a hidden code constant"
    ))
}

pub(crate) fn no_embedding_model() -> McpToolError {
    no_model_configured(
        "embedding",
        "kask.models.embedding_model",
        "HKASK_EMBEDDING_MODEL",
    )
}

pub(crate) fn no_classifier_model() -> McpToolError {
    no_model_configured(
        "classifier",
        "kask.models.classifier_model",
        "HKASK_CLASSIFIER_MODEL",
    )
}

/// Record one inference call's measured usage into the executing
/// tool's result envelope (S-01 token half). One line per generate*
/// call site in this server; embed/rerank return raw vectors/scores and
/// surface no usage at the port — those paths stay unrecorded by API
/// shape, not by omission.
pub(crate) fn record_usage(result: &hkask_types::ports::InferenceResult) {
    hkask_mcp_server::server::record_tool_usage(result.usage.clone());
}

/// Classify a `TriageError` from the PDF triage pipeline into the appropriate
/// `McpToolError` kind: an invalid page spec or an over-budget selection is
/// caller input (`invalid_argument`); `pdftotext`/`pdfimages` spawn failures
/// (binary missing) and wall-clock timeouts are operator-actionable
/// `unavailable` conditions; a page-count mismatch between the two tools is
/// an internal inconsistency (`internal`).
pub(crate) fn map_triage_error(error: crate::ocr::triage::TriageError) -> McpToolError {
    use crate::ocr::triage::TriageError;
    let message = format!("triage failed: {error}");
    match error {
        TriageError::InvalidPageSpec(_) | TriageError::PageBudgetExceeded { .. } => {
            McpToolError::invalid_argument(message)
        }
        TriageError::PdftotextFailed(_)
        | TriageError::PdfimagesFailed(_)
        | TriageError::PdfToolTimedOut { .. } => McpToolError::unavailable(message),
        TriageError::PageCountMismatch { .. } => McpToolError::internal(message),
    }
}

/// Keep credential, transport, input and provider failures distinct at the tool boundary.
pub(crate) fn map_inference_error(error: hkask_types::InferenceError) -> McpToolError {
    use hkask_types::InferenceError;
    let message = error.to_string();
    match error {
        InferenceError::Model(_) | InferenceError::InvalidArgument(_) => {
            McpToolError::invalid_argument(message)
        }
        InferenceError::NotConfigured(_) | InferenceError::Auth(_) => {
            McpToolError::permission_denied(message)
        }
        InferenceError::Connection(_)
        | InferenceError::Overloaded(_)
        | InferenceError::CircuitOpen(_)
        | InferenceError::Timeout(_) => McpToolError::unavailable(message),
        InferenceError::Generation(_)
        | InferenceError::Json(_)
        | InferenceError::VisionUnsupported(_)
        | InferenceError::Unknown { .. } => McpToolError::internal(message),
    }
}

pub(crate) fn map_embedding_error(error: hkask_types::EmbeddingGenerationError) -> McpToolError {
    use hkask_types::EmbeddingGenerationError;
    let message = error.to_string();
    match error {
        EmbeddingGenerationError::NotConfigured(_)
        | EmbeddingGenerationError::Api(401 | 403, _) => McpToolError::permission_denied(message),
        EmbeddingGenerationError::Connection(_)
        | EmbeddingGenerationError::Api(408 | 429 | 500..=599, _) => {
            McpToolError::unavailable(message)
        }
        EmbeddingGenerationError::InvalidRequest(_)
        | EmbeddingGenerationError::DimensionMismatch { .. }
        | EmbeddingGenerationError::Api(400..=499, _) => McpToolError::invalid_argument(message),
        EmbeddingGenerationError::Json(_)
        | EmbeddingGenerationError::EmptyResponse
        | EmbeddingGenerationError::Api(_, _) => McpToolError::internal(message),
    }
}

/// Contained, size-capped read of a caller-supplied text file as UTF-8.
///
/// Single enforcement point for caller-supplied `*_jsonl` tool-argument paths
/// (CWE-22/200/400): the path is resolved through
/// `crate::path_safety::contain_for_read` and read with the shared
/// `MAX_READ_BYTES` cap (via `read_capped`), so an escaping path
/// (`/etc/passwd`, `../../escape`) or an oversized file is rejected with
/// `invalid_argument` before any bytes reach a tool. `label` is the
/// parameter-name context used in error messages.
pub(crate) fn read_text_capped(path: &str, label: &str) -> Result<String, McpToolError> {
    let bytes = crate::path_safety::read_capped(path, crate::path_safety::MAX_READ_BYTES)?;
    String::from_utf8(bytes).map_err(|e| {
        McpToolError::invalid_argument(format!("{label} '{path}' is not valid UTF-8: {e}"))
    })
}

/// Open a `MemoryStore` at the caller-supplied `db_path` with the corpus
/// embedding dimension through the process composition root's shared pool.
/// Single enforcement point for the `MemoryStore::open` + `map_database_error`
/// pattern shared by `corpus_ingest_qa`, `corpus_purge_qa`,
/// `embed_batch_from_jsonl`, and the prompt-builder/assertions services.
/// Fail-closed before any SQLCipher open: an empty passphrase is
/// `permission_denied` (it would silently create an unencrypted DB), never an
/// open attempt. A passphrase mismatch surfaces as `permission_denied`; a
/// corrupted DB is `invalid_argument`; SQLite/SQLCipher failures are
/// `internal`.
pub(crate) fn open_memory_store(
    registry: &hkask_storage::DatabaseRegistry,
    db_path: &str,
    passphrase: &str,
) -> Result<hkask_memory::MemoryStore, McpToolError> {
    if passphrase.is_empty() {
        return Err(passphrase_unavailable());
    }
    let dim = hkask_storage::embedding_dim();
    hkask_memory::MemoryStore::open(registry, db_path, passphrase, dim)
        .map_err(|e| hkask_mcp_server::server::map_database_error(e, "Cannot open memory DB"))
}

/// Open an existing memory DB read-write through the composition root's
/// shared pool, without creating a missing file.
pub(crate) fn open_existing_memory_store(
    registry: &hkask_storage::DatabaseRegistry,
    db_path: &str,
    passphrase: &str,
) -> Result<hkask_memory::MemoryStore, McpToolError> {
    if passphrase.is_empty() {
        return Err(passphrase_unavailable());
    }
    let dim = hkask_storage::embedding_dim();
    hkask_memory::MemoryStore::open_existing(registry, db_path, passphrase, dim)
        .map_err(|e| hkask_mcp_server::server::map_database_error(e, "Cannot open memory DB"))
}

/// Read-only twin of [`open_existing_memory_store`] for the tools that only
/// read (CORP-2): `open_read_only_live` refuses to create the file,
/// initialize schema, or write lease/inventory/data state, while still
/// reading a live WAL-mode database correctly.
pub(crate) fn open_existing_memory_store_read_only(
    db_path: &str,
    passphrase: &str,
) -> Result<hkask_memory::MemoryStore, McpToolError> {
    if passphrase.is_empty() {
        return Err(passphrase_unavailable());
    }
    let dim = hkask_storage::embedding_dim();
    hkask_memory::MemoryStore::open_read_only_live(db_path, passphrase, dim)
        .map_err(|e| hkask_mcp_server::server::map_database_error(e, "Cannot open memory DB"))
}

/// Write `content` to a caller-supplied `output` path under containment.
/// Single enforcement point for the corpus output writes of
/// `corpus_ingest_qa`, `corpus_tag_chunks`, and
/// `PromptBuilderService::build_prompts`. Delegates to the shared
/// `hkask_mcp_server::server::write_contained` primitive: containment plus
/// an atomic same-directory temp-file rename, so a symlink or hardlink
/// planted between check and write cannot redirect the output (repair-plan
/// F4).
/// An escaping path is rejected with `invalid_argument` before any write
/// reaches disk.
pub(crate) fn write_contained(output: &str, content: &str) -> Result<(), McpToolError> {
    // The shared primitive re-runs containment and writes a temporary
    // sibling before atomically replacing the destination (repair-plan F4).
    hkask_mcp_server::server::write_contained(output, content.as_bytes())?;
    Ok(())
}

/// Parse one JSONL line into `T` with the shared strict-reader error
/// mapping (`{label} line {n} is not valid JSON`, 1-based, counting all
/// lines including empty ones). Shared by [`read_jsonl_stream`] and
/// [`read_jsonl`]; the lenient reader keeps its own drop-counting tail.
/// The line source (buffered Result lines vs in-memory `&str` lines) and
/// the trim/skip-empty gate stay per-reader.
fn parse_jsonl_line<T: DeserializeOwned>(
    line: &str,
    label: &str,
    line_no: usize,
) -> Result<T, McpToolError> {
    serde_json::from_str(line).map_err(|e| {
        McpToolError::invalid_argument(format!("{label} line {line_no} is not valid JSON: {e}"))
    })
}

/// Stream a JSONL file line-by-line, parsing each non-empty line into `T`.
///
/// Unlike [`read_jsonl`], this does NOT read the entire file into memory —
/// it opens the file with `BufReader` and reads line-by-line, making it
/// suitable for files that exceed `MAX_READ_BYTES` (e.g. 71.8 MB
/// `chunks.jsonl`). Path containment is still enforced via
/// `contain_for_read`, but the `MAX_READ_BYTES` cap is NOT applied — the
/// file can be arbitrarily large. The caller is responsible for batching
/// the returned iterator if memory is a concern.
///
/// Lines are trimmed and empty lines are skipped. Parse errors are
/// propagated with the 1-based file line number.
pub(crate) fn read_jsonl_stream<T: DeserializeOwned>(
    path: &str,
    label: &str,
) -> Result<Vec<T>, McpToolError> {
    let resolved = crate::path_safety::contain_for_read(path)?;
    let file = std::fs::File::open(&resolved).map_err(|e| {
        McpToolError::invalid_argument(format!("{label} '{path}' cannot be opened: {e}"))
    })?;
    let reader = std::io::BufReader::new(file);
    let mut out = Vec::new();
    for (i, line_result) in std::io::BufRead::lines(reader).enumerate() {
        let line = line_result.map_err(|e| {
            McpToolError::invalid_argument(format!(
                "{label} '{path}' line {} read error: {e}",
                i + 1
            ))
        })?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        out.push(parse_jsonl_line(line, label, i + 1)?);
    }
    Ok(out)
}

/// Read a JSONL file and parse each non-empty line into `T`.
///
/// Path containment and the `MAX_READ_BYTES` size cap are enforced here (via
/// [`read_text_capped`]) — callers pass raw MCP tool-argument paths and this
/// helper is the enforcement point. Cannot-read failures (escape, unresolvable
/// path, oversized file) classify as `invalid_argument` (caller-supplied path).
///
/// Lines are split on newlines, trimmed, and empty lines are skipped. Parse errors
/// are propagated with the 1-based file line number (counting all lines,
/// including empty ones, to match the original per-site error messages).
/// `label` is the parameter-name context used in error messages (e.g.
/// `"chunks_jsonl"`, `"prompts_jsonl"`, `"tagged_jsonl"`).
pub(crate) fn read_jsonl<T: DeserializeOwned>(
    path: &str,
    label: &str,
) -> Result<Vec<T>, McpToolError> {
    let content = read_text_capped(path, label)?;
    let mut out = Vec::new();
    for (i, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        out.push(parse_jsonl_line(line, label, i + 1)?);
    }
    Ok(out)
}

/// Read a JSONL file, dropping malformed lines and returning the count dropped.
///
/// Path containment and the `MAX_READ_BYTES` size cap are enforced here (via
/// [`read_text_capped`]), same as [`read_jsonl`].
///
/// Like [`read_jsonl`] but lenient: lines that fail to parse are silently
/// dropped (no error propagated), and the number of dropped lines is returned
/// so callers can warn or report. Empty lines are not counted as dropped.
pub(crate) fn read_jsonl_lenient<T: DeserializeOwned>(
    path: &str,
    label: &str,
) -> Result<(Vec<T>, usize), McpToolError> {
    let content = read_text_capped(path, label)?;
    let mut out = Vec::new();
    let mut dropped = 0usize;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        match serde_json::from_str::<T>(line) {
            Ok(v) => out.push(v),
            Err(_) => dropped += 1,
        }
    }
    Ok((out, dropped))
}

/// Rough English-text heuristic: floor(tokens / 1.33) whitespace-delimited words.
/// Not a BPE count or a model context limit; Unicode, code and long words can
/// consume many more tokens. No tokenizer dependency is introduced.
pub(crate) fn tokens_to_words(tokens: usize) -> usize {
    ((tokens as f64) / 1.33) as usize
}

pub(crate) struct ChunkWordBounds {
    pub max_tokens: usize,
    pub overlap_tokens: usize,
    pub max_words: usize,
    pub min_words: usize,
    pub overlap_words: usize,
}

impl Default for ChunkWordBounds {
    fn default() -> Self {
        // The documented corpus default is repeated context, never a size floor.
        Self::from_tokens(HkaskSettings::load().chunk_max_tokens(), 64)
    }
}

impl ChunkWordBounds {
    fn from_tokens(max_tokens: usize, overlap_tokens: usize) -> Self {
        let max_words = tokens_to_words(max_tokens);
        Self {
            max_tokens,
            overlap_tokens,
            max_words,
            min_words: (max_words / 4).max(1),
            overlap_words: tokens_to_words(overlap_tokens),
        }
    }
}

/// expect: "Invalid chunk budgets fail before any input is read or output written."
/// [P4] Motivating: reject non-progress settings rather than hang or silently ignore them.
/// pre: optional token targets; omitted max resolves the existing setting
/// post: max_words > overlap_words and max_words > 0; positive overlap repeats words
/// post: omitted overlap resolves Default; zero means no repetition through the same engine
pub(crate) fn chunk_word_bounds(
    max_tokens: Option<usize>,
    overlap_tokens: Option<usize>,
) -> Result<ChunkWordBounds, McpToolError> {
    let defaults = ChunkWordBounds::default();
    let bounds = ChunkWordBounds::from_tokens(
        max_tokens.unwrap_or(defaults.max_tokens),
        overlap_tokens.unwrap_or(defaults.overlap_tokens),
    );
    if bounds.max_words == 0 {
        return Err(McpToolError::invalid_argument(
            "max_tokens must be at least 2 (the approximate budget must contain a word)",
        ));
    }
    if bounds.overlap_tokens >= bounds.max_tokens
        || bounds.overlap_words >= bounds.max_words
        || (bounds.overlap_tokens > 0 && bounds.overlap_words == 0)
    {
        return Err(McpToolError::invalid_argument(
            "overlap_tokens must be 0 or yield at least one word, and be smaller than max_tokens in both tokens and effective words",
        ));
    }
    Ok(bounds)
}

/// Serialize typed passages and their normalized-source spans into JSON.
pub(crate) fn serialize_passages(passages: &[TextChunk]) -> Vec<serde_json::Value> {
    passages
        .iter()
        .map(|chunk| {
            json!({
                "entity_ref": chunk.entity_ref,
                "text": chunk.text,
                "source_span": chunk.source_span,
            })
        })
        .collect()
}

/// Chunk cleaned structural text with the shared word-window engine.
/// `DocStructure::text()` preserves heading markers, so office documents and
/// plain text use the same boundary detection, cleaning and overlap contract.
pub(crate) fn chunk_structure(
    text: &str,
    entity_ref_prefix: &str,
    min_words: usize,
    max_words: usize,
    boundary: &str,
    overlap_words: usize,
) -> Result<Vec<TextChunk>, McpToolError> {
    let config = hkask_memory::text_chunking::ChunkConfig::new(
        min_words,
        max_words,
        overlap_words,
        boundary,
    )
    .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
    Ok(hkask_memory::text_chunking::chunk_text_with_config(text, entity_ref_prefix, config).chunks)
}

// ── Test seam ─────────────────────────────────────────────────────────────

/// Canonical test passphrase. Handler-level tests cannot carry a passphrase
/// in their requests (the field is resolved server-side only), so they seed
/// the process-wide capture with this value via `seed_test_passphrase`.
/// Direct store constructions (`open_memory_store`, service request fields)
/// reference the same constant so both resolution paths agree on one DB key.
#[cfg(test)]
pub(crate) const TEST_PASSPHRASE: &str = "corpus-test-passphrase";

#[cfg(test)]
static TEST_PASSPHRASE_SEED: std::sync::OnceLock<()> = std::sync::OnceLock::new();

/// Seed the process-wide corpus passphrase capture for tests — the same
/// `set_corpus_db_passphrase` seam a governed launch uses. Idempotent per
/// process: only the first call actually sets (the guard prevents the
/// already-set warning under parallel test execution); every later call is
/// a no-op.
#[cfg(test)]
pub(crate) fn seed_test_passphrase() {
    if TEST_PASSPHRASE_SEED.set(()).is_ok() {
        set_corpus_db_passphrase(Some(TEST_PASSPHRASE.to_string()));
    }
}

/// A panic-stub inference port for handler-level fixtures that must never
/// reach a model — the shared `NoInference` contract. Each file's message
/// rides its construction site (`NoInference("chunk fixtures must not
/// invoke inference")`), so a leaked call's diagnostic still names the
/// fixture surface that leaked it.
#[cfg(test)]
pub(crate) struct NoInference(pub &'static str);

#[cfg(test)]
impl hkask_types::InferencePort for NoInference {
    fn generate(
        &self,
        _: &str,
        _: &hkask_types::template::LLMParameters,
        _: Option<&[hkask_types::ChatToolDefinition]>,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<hkask_types::InferenceResult, hkask_types::InferenceError>,
                > + Send
                + '_,
        >,
    > {
        panic!("{}", self.0)
    }
}

/// Build a `CorpusServer` over `port` for handler-level tests — the shared
/// construction choreography of the no-inference fixtures: seed the test
/// passphrase, wrap the port in the LLM OCR executor, construct the server.
/// The panic-stub port itself is shared (`NoInference`); each file's panic
/// message rides its construction site.
#[cfg(test)]
pub(crate) fn corpus_test_server(
    port: std::sync::Arc<dyn hkask_types::InferencePort>,
) -> crate::CorpusServer {
    seed_test_passphrase();
    let ocr = std::sync::Arc::new(crate::ocr::llm_ocr::LlmOcrExecutor::new(
        std::sync::Arc::clone(&port),
    ));
    crate::CorpusServer::new(
        hkask_types::WebID::new(),
        None,
        port,
        Default::default(),
        ocr,
        crate::db_scope::CorpusDbScopes::new(),
    )
}

/// Point `HKASK_TEMPLATE_ROOT` at the repository's shipped template registry
/// for this test process. `render_docproc_template` refuses to fall back to
/// the working directory or the build checkout — its contract is "repository
/// tests must set it explicitly" — so tests exercising the OCR executor and
/// docproc rendering paths seed the root themselves. Idempotent per process
/// (the guard makes the one-shot write single); a pre-existing value from the
/// environment is respected, never overridden.
#[cfg(test)]
pub(crate) fn seed_registry_template_root() {
    static TEMPLATE_ROOT_SEEDED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if TEMPLATE_ROOT_SEEDED.set(()).is_ok()
        && std::env::var_os("HKASK_TEMPLATE_ROOT")
            .filter(|root| !root.is_empty())
            .is_none()
    {
        let registry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../registry");
        // SAFETY: test-only single write of a constant value, guarded by the
        // OnceLock above — the same accepted pattern as the media server's
        // artifacts-dir test fixtures. Under nextest each test runs in its
        // own process; under plain `cargo test` the guard makes this exactly
        // one write for the whole process.
        unsafe { std::env::set_var("HKASK_TEMPLATE_ROOT", registry) };
    }
}

/// A non-blank page image for vision-path tests: white ground with a
/// text-sized ink block. Uniform images (a 1x1 `TINY_PNG`, an all-black
/// `new_rgb8`) are BLANK under `ocr::blank` — the executor's blank gate
/// short-circuits them before the vision call, so tests exercising the
/// vision path must send inked pages.
#[cfg(test)]
pub(crate) fn inked_page() -> image::DynamicImage {
    let mut buffer = image::RgbImage::from_pixel(64, 64, image::Rgb([255, 255, 255]));
    for y in 20..40 {
        for x in 10..50 {
            buffer.put_pixel(x, y, image::Rgb([30, 30, 30]));
        }
    }
    image::DynamicImage::ImageRgb8(buffer)
}

/// Write a minimal multi-page text PDF: one Helvetica line run per page.
/// `pages[index]` is the text of page `index + 1`; lines split on `\n`.
/// Real Poppler reads it, so triage/partial-extraction tests exercise the
/// same pdftotext path as production.
#[cfg(test)]
pub(crate) fn write_text_pdf(path: &std::path::Path, pages: &[&str]) -> std::io::Result<()> {
    use std::io::{Seek, Write};

    fn object(
        file: &mut std::fs::File,
        offsets: &mut Vec<u64>,
        id: usize,
        body: &str,
    ) -> std::io::Result<()> {
        offsets.push(file.stream_position()?);
        writeln!(file, "{id} 0 obj\n{body}\nendobj")?;
        Ok(())
    }

    let mut file = std::fs::File::create(path)?;
    file.write_all(b"%PDF-1.4\n")?;
    let mut offsets = Vec::new();
    let kids = (0..pages.len())
        .map(|index| format!("{} 0 R", 4 + index * 2))
        .collect::<Vec<_>>()
        .join(" ");
    object(
        &mut file,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R >>",
    )?;
    object(
        &mut file,
        &mut offsets,
        2,
        &format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()),
    )?;
    object(
        &mut file,
        &mut offsets,
        3,
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    )?;
    for (index, text) in pages.iter().enumerate() {
        let page_id = 4 + index * 2;
        let content_id = page_id + 1;
        object(
            &mut file,
            &mut offsets,
            page_id,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>"
            ),
        )?;
        let mut stream = String::from("BT /F1 12 Tf 40 760 Td 16 TL\n");
        for line in text.lines() {
            let escaped = line
                .replace('\\', "\\\\")
                .replace('(', "\\(")
                .replace(')', "\\)");
            stream.push_str(&format!("({escaped}) Tj T*\n"));
        }
        stream.push_str("ET\n");
        object(
            &mut file,
            &mut offsets,
            content_id,
            &format!("<< /Length {} >>\nstream\n{stream}endstream", stream.len()),
        )?;
    }
    let xref = file.stream_position()?;
    let size = 4 + pages.len() * 2;
    writeln!(file, "xref\n0 {size}\n0000000000 65535 f ")?;
    for offset in &offsets {
        writeln!(file, "{offset:010} 00000 n ")?;
    }
    writeln!(
        file,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_generation_parameters_preserve_extraction_profile() {
        let params = structured_generation_parameters();
        assert_eq!(
            (
                params.temperature,
                params.top_p,
                params.frequency_penalty,
                params.presence_penalty,
                params.top_k,
                params.min_p,
                params.typical_p,
                params.thinking_allowed,
            ),
            (0.1, 0.95, 0.0, 0.0, 0, 0.0, 0.0, false)
        );
        assert_eq!(
            (params.seed, params.system_prompt, params.timeout_hint_secs),
            (None, None, None)
        );
    }

    /// F1 pin: an empty passphrase is refused with `permission_denied`
    /// BEFORE any SQLCipher open — no DB file may be created when the
    /// credential is unavailable.
    #[test]
    fn open_memory_store_refuses_empty_passphrase_before_any_db_open() {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("never-created.db");
        let error = match open_memory_store(
            &hkask_storage::DatabaseRegistry::new(),
            db_path.to_str().expect("utf-8 path"),
            "",
        ) {
            Ok(_) => panic!("empty passphrase must be refused"),
            Err(error) => error,
        };
        assert_eq!(
            error.kind,
            hkask_types::McpErrorKind::PermissionDenied,
            "{error:?}"
        );
        assert!(
            error.message.contains("HKASK_DB_PASSPHRASE"),
            "the refusal must name the credential: {error:?}"
        );
        assert!(
            !db_path.exists(),
            "no DB file may be created when the credential is refused"
        );
    }

    /// F1 pin: the resolver is fail-closed — it either returns a non-empty
    /// passphrase or an error naming the credential, never an empty string
    /// a caller could pass on to a DB open.
    /// A db_path naming a nonexistent database inside the allowed roots is
    /// refused before any SQLCipher open — no stray DB file is created
    /// behind a typo (the storage layer opens create-if-missing; live
    /// 2026-10-04: corpus_centroid on a fresh path created a 128KB empty DB
    /// and errored "No embeddings found").
    #[test]
    fn existing_db_refuses_before_any_db_creation() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/helpers-test");
        std::fs::create_dir_all(&root).expect("fixture root");
        let directory = tempfile::tempdir_in(root).expect("tempdir");
        let db_path = directory
            .path()
            .join("never-created.db")
            .to_str()
            .expect("utf-8 path")
            .to_string();
        for resolve in [existing_db, existing_db_read_only] {
            let error = match resolve(&db_path) {
                Ok(_) => panic!("nonexistent db must be refused"),
                Err(error) => error,
            };
            assert_eq!(
                error.kind,
                hkask_types::McpErrorKind::NotFound,
                "a caller-named missing DB is not_found: {error:?}"
            );
        }
        let error = match existing_db(&db_path) {
            Ok(_) => panic!("nonexistent db must be refused"),
            Err(error) => error,
        };
        assert_eq!(
            error.kind,
            hkask_types::McpErrorKind::NotFound,
            "a caller-named missing DB is not_found per the canonical classification: {error:?}"
        );
        assert!(
            error.message.contains("embedding database does not exist"),
            "the refusal names the condition: {error:?}"
        );
        assert!(
            !std::path::Path::new(&db_path).exists(),
            "no DB file may be created by the refusal path"
        );
    }

    #[test]
    fn seeded_resolution_never_returns_an_empty_passphrase() {
        seed_test_passphrase();
        let resolved = resolve_corpus_passphrase().expect("seeded passphrase must resolve");
        assert!(!resolved.is_empty());
    }
}
