//! Deterministic chunk-retrieval calibration representations.

use crate::{CorpusServer, McpToolError, Parameters, execute_tool, tool, tool_router};
use hkask_memory::text_chunking::{
    ChunkConfig, TextChunk, chunk_text_with_config, filter_boilerplate_pages_with_report,
    normalize_chunk_words, retained_boilerplate_signals, sanitize_text,
};
use hkask_memory::{BundleAsset, BundleManifest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;

const REFERENCE_MIN_WORDS: usize = 50;
const REFERENCE_MAX_WORDS: usize = 100;
const REFERENCE_SENTENCE_BOUNDARY: &str = ".!?";

/// Shipped-bundle part size (1 GiB). A sealed corpus database of up to
/// ~1 TiB splits into at most 999 three-digit-suffixed parts, which is the
/// naming ceiling the installer's reassembly relies on.
const BUNDLE_PART_BYTES: usize = 1024 * 1024 * 1024;
const BUNDLE_MAX_PARTS: usize = 999;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct AcceptedSource {
    pub source: String,
    pub raw_path: String,
    pub raw_sha256: String,
    pub canonical_path: String,
    pub canonical_sha256: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ChunkPolicyParams {
    pub min_words: usize,
    pub max_words: usize,
    pub overlap_words: usize,
    pub sentence_boundary: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildChunkRepresentationsRequest {
    pub accepted_sources: Vec<AcceptedSource>,
    pub output_dir: String,
    pub entity_ref_prefix: String,
    pub current_policy: ChunkPolicyParams,
    pub fine_policy: ChunkPolicyParams,
    pub parent_policy: ChunkPolicyParams,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingInventoryRequest {
    /// Exact shard JSONL whose entity references must be reconciled.
    pub chunks_jsonl: String,
    /// Existing SQLCipher embedding database. Inventory never creates a database.
    pub db_path: String,
    /// Provider-confirmed model identity required for every durable row.
    pub expected_model: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportBundleRequest {
    /// Sealed calibration run directory holding run-identity.json,
    /// representations/manifest.json, and <index_name>.db.
    pub run_dir: String,
    /// Directory the shippable package is written to; must not already
    /// contain bundle.json.
    pub output_dir: String,
    /// Registration identity of the corpus (e.g. "zk-ref-open"); also the
    /// shipped database's file stem.
    pub source_id: String,
    /// Human-readable registration display name carried by the bundle.
    pub display_name: String,
    /// The sealed index to ship (e.g. "fine").
    pub index_name: String,
    /// The openly-known key the shipped database is locked with. The corpus
    /// is openly licensed — this is the transport wrapper the database
    /// format requires, not secrecy — so the key is public data pinned in
    /// the git-committed bundle.json. Minimum 8 characters.
    pub bundle_key: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Provenance {
    raw_path: String,
    raw_sha256: String,
    canonical_path: String,
    canonical_sha256: String,
    canonical_normalization: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct RepresentationRow {
    entity_ref: String,
    source: String,
    text: String,
    word_count: usize,
    provenance: Provenance,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ChildParentRow {
    child_ref: String,
    source: String,
    parent_refs: Vec<String>,
    provenance: Provenance,
}

#[derive(Clone, Debug, Serialize)]
struct Artifact {
    path: String,
    sha256: String,
    rows: usize,
}

#[derive(Debug, Serialize)]
struct PolicyManifest {
    engine: &'static str,
    word_unit: &'static str,
    boundary_preference: &'static str,
    final_remainder: &'static str,
    min_words: usize,
    max_words: usize,
    overlap_words: usize,
    sentence_boundary: String,
}

#[derive(Debug, Serialize)]
struct SourceFilterExclusion {
    reason: String,
    boundary_unit: String,
    start: usize,
    end: usize,
    removed_words: usize,
}

#[derive(Debug, Serialize)]
struct SourceFilterReport {
    input_words: usize,
    retained_words: usize,
    exclusions: Vec<SourceFilterExclusion>,
}

#[derive(Debug, Serialize)]
struct RepresentationManifest {
    schema_version: u32,
    entity_ref_prefix: String,
    accepted_sources: Vec<AcceptedSource>,
    boilerplate_exclusion_reports: BTreeMap<String, SourceFilterReport>,
    policies: BTreeMap<&'static str, PolicyManifest>,
    artifacts: BTreeMap<&'static str, Artifact>,
    validation: ValidationReport,
}

#[derive(Debug, Serialize)]
struct ValidationReport {
    accepted_source_count: usize,
    boilerplate_filter_applied: bool,
    unique_entity_refs: bool,
    normalized_source_reconstruction: bool,
    every_child_mapped: bool,
    every_parent_exists: bool,
    child_map_parent_sources_agree: bool,
}

#[derive(Clone, Copy, Debug)]
struct WordSpan {
    start: usize,
    end: usize,
}

struct SourceRepresentations {
    reference: Vec<RepresentationRow>,
    current: Vec<RepresentationRow>,
    children: Vec<RepresentationRow>,
    parents: Vec<RepresentationRow>,
    child_parent_map: Vec<ChildParentRow>,
}

/// expect: "I can compare chunk policies over the same furniture-filtered accepted source view without losing or relabeling retained text."
/// [P3] Motivating: one deterministic construction publishes comparable retrieval policies.
/// [P1] Constraining: accepted source identity and provenance remain explicit.
/// [P4] Constraining: incomplete coverage, reconstruction, or hierarchy fails before publication.
/// pre: source hashes and complete word-window policies are caller supplied.
/// post: one atomic manifest names validated source exclusions plus reference, current, child, parent, and map artifacts.
#[tool_router(router = calibration_router, vis = "pub")]
impl CorpusServer {
    #[tool(
        description = "Build one validated calibration manifest over the same canonical boilerplate-filtered source view used by production chunking. It contains source-level exclusion reports; the fixed greedy sentence-bounded 100-word/no-overlap reference with a final sub-50-word remainder merged backward; the current hkask-memory shared chunk contract with complete policy parameters; and deterministic fine children, source-faithful parents, and a complete child-to-parent map. Every row carries entity_ref, source, text, word_count, and raw/canonical provenance. Fails before publication on empty retained sources, source omission, duplicate IDs, reconstruction failure, incomplete maps, missing parents, or source disagreement."
    )]
    pub async fn corpus_build_chunk_representations(
        &self,
        Parameters(request): Parameters<BuildChunkRepresentationsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_build_chunk_representations", async move {
            tokio::task::spawn_blocking(move || build_representations(request))
                .await
                .map_err(|e| {
                    hkask_mcp_server::map_join_error(e, "corpus_build_chunk_representations")
                })?
        })
        .await
    }

    /// expect: "An interrupted calibration can retry only refs not durably stored under its confirmed model."
    /// [P4] Motivating: recovery is derived from durable state rather than response-file existence.
    /// [P1] Constraining: inventory is bounded to caller-supplied shard identities.
    /// pre: chunks_jsonl and an existing database identify one calibration shard.
    /// post: returns exact sorted missing, model-mismatched, and retry entity-reference sets without writing.
    #[tool(
        description = "Reconcile one calibration shard against an existing durable embedding database. Returns exact sorted missing refs, refs stored under a different model, their union as retry_entity_refs, and a complete flag. The expected_model must be the provider-confirmed actual identity; the tool never embeds or creates a database."
    )]
    pub async fn corpus_embedding_inventory(
        &self,
        Parameters(request): Parameters<EmbeddingInventoryRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_embedding_inventory", async move {
            tokio::task::spawn_blocking(move || embedding_inventory(request))
                .await
                .map_err(|e| hkask_mcp_server::map_join_error(e, "corpus_embedding_inventory"))?
        })
        .await
    }

    /// expect: "A sealed corpus becomes a shippable package through one
    /// verified path — seal checks, public-key rekey, hash-pinned parts."
    /// [P3] Motivating: distribution is a pipeline stage, not a hand-copied
    /// directory.
    /// [P1] Constraining: the sealed run is never modified; every emitted
    /// asset is hash-pinned in a manifest that round-trips through the
    /// production admission loader.
    /// [P4] Constraining: a seal mismatch, wrong key, or pin inconsistency
    /// fails before the package is declared.
    /// pre: run_dir holds a sealed calibration run (run-identity.json,
    /// representations/manifest.json, <index_name>.db) under this machine's
    /// DB passphrase; output_dir contains no bundle.json.
    /// post: output_dir holds the split database parts, both metadata
    /// assets, and bundle.json naming every asset hash plus the content
    /// pins and the public bundle key.
    #[tool(
        description = "Export one sealed calibration run as a shippable corpus bundle: verify the run's seal (database and representations digests against run-identity.json), copy and rekey the database from this machine's passphrase to the caller-named PUBLIC bundle key, measure the content pins (model, dimensions, passage count), split into hash-pinned 1 GiB parts, and write bundle.json — the git-pinned manifest federated admission consumes. The manifest pins its per-run release_tag (corpus-<source_id>-<run_id>) so a published corpus is immutable across later runs. The sealed run is never modified. Fails closed on seal mismatch, missing artifacts, an existing bundle.json, or a bundle key under 8 characters."
    )]
    pub async fn corpus_export_bundle(
        &self,
        Parameters(request): Parameters<ExportBundleRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "corpus_export_bundle", async move {
            tokio::task::spawn_blocking(move || export_bundle(request))
                .await
                .map_err(|e| hkask_mcp_server::map_join_error(e, "corpus_export_bundle"))?
        })
        .await
    }
}

fn embedding_inventory(
    request: EmbeddingInventoryRequest,
) -> Result<serde_json::Value, McpToolError> {
    if request.expected_model.trim().is_empty() {
        return Err(McpToolError::invalid_argument(
            "expected_model must be non-empty",
        ));
    }
    let db_path = crate::helpers::existing_db_read_only(&request.db_path)?;

    // The DB passphrase resolves server-side only (fail-closed; never an
    // empty-key open).
    let passphrase = crate::helpers::resolve_corpus_passphrase()?;

    #[derive(Deserialize)]
    struct InventoryChunkRow {
        entity_ref: Option<serde_json::Value>,
    }

    // Stream line-by-line so large calibration shards (e.g. 260 MB
    // fine-children.jsonl) do not hit the 32 MiB full-file read cap or retain
    // full passage text in memory when only entity_ref is needed.
    let rows =
        crate::read_jsonl_stream::<InventoryChunkRow>(&request.chunks_jsonl, "chunks_jsonl")?;
    let mut requested = BTreeSet::new();
    for (index, row) in rows.iter().enumerate() {
        let entity_ref = row
            .entity_ref
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                McpToolError::invalid_argument(format!(
                    "chunks_jsonl line {} has no non-empty entity_ref",
                    index + 1
                ))
            })?;
        if !requested.insert(entity_ref.to_string()) {
            return Err(McpToolError::invalid_argument(format!(
                "chunks_jsonl contains duplicate entity_ref: {entity_ref}"
            )));
        }
    }
    if requested.is_empty() {
        return Err(McpToolError::invalid_argument(
            "chunks_jsonl contains no entity refs",
        ));
    }

    let requested_refs = requested.iter().cloned().collect::<Vec<_>>();
    let store = crate::helpers::open_existing_memory_store_read_only(&db_path, &passphrase)?;
    let stored = store
        .embedding_models_for_refs(&requested_refs)
        .map_err(|error| McpToolError::internal(format!("cannot inventory embeddings: {error}")))?;

    let mut stored_by_ref = BTreeMap::<String, Vec<String>>::new();
    for (entity_ref, model) in stored {
        stored_by_ref.entry(entity_ref).or_default().push(model);
    }
    if let Some((entity_ref, models)) = stored_by_ref.iter().find(|(_, models)| models.len() != 1) {
        return Err(McpToolError::failed_precondition(format!(
            "embedding database contains {} durable rows for entity_ref {entity_ref}",
            models.len()
        )));
    }

    let mut missing_entity_refs = Vec::new();
    let mut mismatched_model_entity_refs = Vec::new();
    let mut retry_entity_refs = Vec::new();
    let mut stored_matching_model = 0usize;
    for entity_ref in &requested_refs {
        match stored_by_ref.get(entity_ref) {
            None => {
                missing_entity_refs.push(entity_ref.clone());
                retry_entity_refs.push(entity_ref.clone());
            }
            Some(models) if models[0] == request.expected_model => {
                stored_matching_model += 1;
            }
            Some(models) => {
                mismatched_model_entity_refs.push(serde_json::json!({
                    "entity_ref": entity_ref,
                    "stored_model": models[0],
                }));
                retry_entity_refs.push(entity_ref.clone());
            }
        }
    }

    let complete = retry_entity_refs.is_empty();
    Ok(serde_json::json!({
        "requested": requested_refs.len(),
        "stored_matching_model": stored_matching_model,
        "missing_entity_refs": missing_entity_refs,
        "mismatched_model_entity_refs": mismatched_model_entity_refs,
        "retry_entity_refs": retry_entity_refs,
        "complete": complete,
        "expected_model": request.expected_model,
    }))
}

/// Tables present in the authoring run but excluded from the shipped copy.
///
/// Federated recall opens a sealed source read-only and reads exactly two
/// tables: `embeddings` (metadata + vector) and `vec_embeddings` (KNN).
/// `hmems` is producer-owned — the read-write memory path migrates and reads
/// it, and the federated path deliberately never does
/// (`federated_recall.rs` — "`hmems`, being producer-owned and never read
/// here, carries"). It is the largest table in the zk-ref-open fine index
/// (576 MB of 3.28 GB) and shipping it inflates every install's download for
/// data no shipped read path touches.
///
/// A stripped copy is a read-only artifact: `hmems` is the join key
/// `MemoryStore::delete_orphaned_embeddings` uses, so opening a stripped copy
/// read-write would read every embedding as an orphan. Admission opens it
/// read-only, which is the only supported access.
const DISTRIBUTION_EXCLUDED_TABLES: &[&str] = &["hmems"];

/// The distribution stage of the corpus pipeline: turn one sealed calibration
/// run into a shippable, hash-pinned bundle. The sealed run is never
/// modified; the shipped copy is rekeyed to the caller-named PUBLIC bundle
/// key (the corpus is openly licensed — the encryption is the transport
/// wrapper the database format requires, not secrecy), so a fresh install
/// opens it with zero per-machine processing and passphrase rotation can
/// never orphan it.
fn export_bundle(request: ExportBundleRequest) -> Result<serde_json::Value, McpToolError> {
    for (field, value) in [
        ("run_dir", &request.run_dir),
        ("output_dir", &request.output_dir),
        ("source_id", &request.source_id),
        ("display_name", &request.display_name),
        ("index_name", &request.index_name),
        ("bundle_key", &request.bundle_key),
    ] {
        if value.trim().is_empty() {
            return Err(McpToolError::invalid_argument(format!(
                "{field} must be non-empty"
            )));
        }
    }
    if request.bundle_key.len() < 8 {
        return Err(McpToolError::invalid_argument(
            "bundle_key must be at least 8 characters (the rekey target's minimum)",
        ));
    }
    // source_id and index_name become file names: one path component each.
    for (field, value) in [
        ("source_id", &request.source_id),
        ("index_name", &request.index_name),
    ] {
        hkask_mcp_server::validate_identifier(field, value, 128)?;
        if value.starts_with('.') {
            return Err(McpToolError::invalid_argument(format!(
                "{field} must not start with '.'"
            )));
        }
    }
    // The derived per-run release tag must be publishable: git/GitHub tag
    // names cannot carry ':' (which validate_identifier allows for other
    // identifier uses) or non-ASCII, and GitHub caps a tag at 100
    // characters. Fail at the input boundary rather than emitting a
    // manifest whose release cannot be created.
    if !request
        .source_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err(McpToolError::invalid_argument(format!(
            "source_id '{}' cannot appear in a release tag (allowed: ASCII alphanumerics, '.', '_' or '-')",
            request.source_id
        )));
    }
    if request.source_id.len() + "corpus-".len() + 1 + 64 > 100 {
        return Err(McpToolError::invalid_argument(format!(
            "source_id '{}' is too long for a per-run release tag (corpus-<source_id>-<run_id> must be at most 100 characters)",
            request.source_id
        )));
    }
    // The sealed run is read; an absent run_dir inside the roots is not_found
    // below, one outside them is refused here. Canonicalize the run dir and
    // every child: `is_file` follows symlinks, so a child symlink could
    // otherwise read (and hash) a file outside the roots.
    let output_dir = crate::path_safety::contain_for_write(&request.output_dir)?;
    let run_dir = crate::helpers::contained_for_read_or_absent(&request.run_dir)?;
    let run_dir = match run_dir.canonicalize() {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(McpToolError::not_found(format!(
                "run directory not found: {}",
                run_dir.display()
            )));
        }
        Err(error) => {
            return Err(hkask_mcp_server::server::map_io_error(
                error,
                "Cannot resolve the run directory",
            ));
        }
    };
    let database_path = contained_export_child(
        &run_dir,
        &format!("{}.db", request.index_name),
        "sealed database",
    )?;
    let identity_path = contained_export_child(&run_dir, "run-identity.json", "run identity")?;
    let representations_path = contained_export_child(
        &run_dir,
        "representations/manifest.json",
        "representations manifest",
    )?;
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(&identity_path).map_err(|error| {
            hkask_mcp_server::server::map_io_error(error, "Cannot read run identity")
        })?)
        .map_err(|error| {
            McpToolError::invalid_argument(format!("run identity is not valid JSON: {error}"))
        })?;
    let string_field = |name: &str| -> Result<&str, McpToolError> {
        identity[name].as_str().ok_or_else(|| {
            McpToolError::invalid_argument(format!("run identity is missing {name}"))
        })
    };
    let run_id = string_field("run_id")?;
    let pinned_index = identity["indexes"][&request.index_name]
        .as_str()
        .ok_or_else(|| {
            McpToolError::invalid_argument(format!(
                "run identity has no index pin for '{}'",
                request.index_name
            ))
        })?;
    let pinned_representations = string_field("representations_manifest_sha256")?;
    let actual_model = string_field("actual_embedding_model")?;

    let database_digest = sha256_file(&database_path)?;
    if !database_digest.eq_ignore_ascii_case(pinned_index) {
        return Err(McpToolError::failed_precondition(format!(
            "sealed database digest {database_digest} does not match the run identity's '{}' pin {pinned_index}",
            request.index_name
        )));
    }
    let representations_digest = sha256_file(&representations_path)?;
    if !representations_digest.eq_ignore_ascii_case(pinned_representations) {
        return Err(McpToolError::failed_precondition(format!(
            "representations manifest digest {representations_digest} does not match the run identity pin {pinned_representations}"
        )));
    }

    let bundle_path = output_dir.join("bundle.json");
    if bundle_path.exists() {
        return Err(McpToolError::invalid_argument(format!(
            "refusing to overwrite an existing bundle: {}",
            bundle_path.display()
        )));
    }
    fs::create_dir_all(&output_dir).map_err(|error| {
        hkask_mcp_server::server::map_io_error(error, "Cannot create the output dir")
    })?;
    // One staging directory per export: a fixed `.export-work` let a
    // concurrent export delete another's active staged database. The
    // TempDir removes only this export's staging on drop.
    let work_dir = tempfile::Builder::new()
        .prefix(".export-work-")
        .tempdir_in(&output_dir)
        .map_err(|error| {
            hkask_mcp_server::server::map_io_error(error, "Cannot create the export work dir")
        })?;

    export_bundle_staged(
        &request,
        &run_dir,
        &output_dir,
        work_dir.path(),
        &database_path,
        run_id,
        actual_model,
    )
}

/// Resolve one sealed-run child and require it to stay inside the
/// canonical run directory. `is_file` follows symlinks; this does not.
fn contained_export_child(
    run_dir: &Path,
    relative: &str,
    artifact: &str,
) -> Result<std::path::PathBuf, McpToolError> {
    let path = run_dir.join(relative);
    let canonical = path.canonicalize().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            McpToolError::not_found(format!(
                "{artifact} not found in the run directory: {}",
                path.display()
            ))
        } else {
            hkask_mcp_server::server::map_io_error(error, &format!("Cannot resolve {artifact}"))
        }
    })?;
    if !canonical.starts_with(run_dir) {
        return Err(McpToolError::invalid_argument(format!(
            "{artifact} escapes the run directory: {}",
            canonical.display()
        )));
    }
    Ok(canonical)
}

fn export_bundle_staged(
    request: &ExportBundleRequest,
    run_dir: &Path,
    output_dir: &Path,
    work_dir: &Path,
    sealed_database: &Path,
    run_id: &str,
    actual_model: &str,
) -> Result<serde_json::Value, McpToolError> {
    let machine_passphrase = crate::helpers::resolve_corpus_passphrase()?;
    let work_database = work_dir.join("bundle.db");
    let work_str = work_database.display().to_string();
    let sealed_str = sealed_database.display().to_string();
    // Read-once/write-once: export directly from the sealed run to the
    // bundle-keyed copy. A copy followed by an in-place rotation would read
    // and write the multi-GB bytes twice and peak at three on-disk copies.
    hkask_storage::export_database_keyed(
        &sealed_str,
        &machine_passphrase,
        &work_str,
        &request.bundle_key,
    )
    .map_err(|error| {
        McpToolError::failed_precondition(format!(
            "exporting the sealed run under the bundle key failed: {error}"
        ))
    })?;
    for suffix in ["-wal", "-shm"] {
        let sidecar = work_dir.join(format!("bundle.db{suffix}"));
        if sidecar.exists() {
            let size = sidecar
                .metadata()
                .map_err(|error| {
                    hkask_mcp_server::server::map_io_error(
                        error,
                        "Cannot inspect an export sidecar",
                    )
                })?
                .len();
            if size > 0 {
                return Err(McpToolError::failed_precondition(format!(
                    "the rekeyed copy left a non-empty {suffix} sidecar ({size} bytes) — not sealed"
                )));
            }
            fs::remove_file(&sidecar).map_err(|error| {
                hkask_mcp_server::server::map_io_error(error, "Cannot remove an export sidecar")
            })?;
        }
    }

    // Strip producer-owned tables the read-only distribution path never reads,
    // then reclaim their pages. Federated recall reads exactly `embeddings` and
    // `vec_embeddings`; `hmems` is the largest table in the zk-ref-open fine
    // index and no federated read path touches it. The authoring run keeps its
    // rows — only this shipped copy is stripped. Stripping must happen BEFORE
    // the content pins are measured, so the recorded passage count describes
    // the artifact that actually ships.
    hkask_storage::strip_producer_tables(
        &work_str,
        &request.bundle_key,
        DISTRIBUTION_EXCLUDED_TABLES,
    )
    .map_err(|error| {
        McpToolError::failed_precondition(format!(
            "stripping producer-owned tables from the distribution copy failed: {error}"
        ))
    })?;

    // Content pins, measured from the rekeyed copy under the bundle key —
    // exactly what admission later verifies against them.
    let (model, dimensions, passage_count) = read_bundle_pins(&work_str, &request.bundle_key)?;
    if model != actual_model {
        return Err(McpToolError::failed_precondition(format!(
            "stored model '{model}' differs from the run identity's actual model '{actual_model}'"
        )));
    }

    let mut assets = split_into_parts(&work_database, output_dir, &request.source_id)?;
    let part_count = assets.len();
    let identity_asset = output_dir.join("run-identity.json");
    let representations_asset = output_dir.join("representations-manifest.json");
    // The output directory was contained, but a pre-existing child symlink
    // or hardlink must not redirect these writes outside it. Use the shared
    // atomic-writer helper instead of `fs::copy`/`File::create`.
    let mut identity_source =
        fs::File::open(run_dir.join("run-identity.json")).map_err(|error| {
            hkask_mcp_server::server::map_io_error(error, "Cannot read the run identity asset")
        })?;
    let mut identity_dest =
        hkask_mcp_server::server::open_contained_for_write(&identity_asset.to_string_lossy())?;
    std::io::copy(&mut identity_source, &mut identity_dest).map_err(|error| {
        hkask_mcp_server::server::map_io_error(error, "Cannot place the run identity asset")
    })?;
    identity_dest.commit()?;
    let mut representations_source =
        fs::File::open(run_dir.join("representations").join("manifest.json")).map_err(|error| {
            hkask_mcp_server::server::map_io_error(error, "Cannot read the representations asset")
        })?;
    let mut representations_dest = hkask_mcp_server::server::open_contained_for_write(
        &representations_asset.to_string_lossy(),
    )?;
    std::io::copy(&mut representations_source, &mut representations_dest).map_err(|error| {
        hkask_mcp_server::server::map_io_error(error, "Cannot place the representations asset")
    })?;
    representations_dest.commit()?;
    assets.push(BundleAsset {
        name: "run-identity.json".to_string(),
        sha256: sha256_file(&identity_asset)?,
    });
    assets.push(BundleAsset {
        name: "representations-manifest.json".to_string(),
        sha256: sha256_file(&representations_asset)?,
    });

    // Whole-database pin: the parts are transport chunks and are deleted after
    // installation, so admission needs a digest of the assembled rekeyed
    // database to bind the live file to this git-pinned manifest.
    let database_sha256 = sha256_file(&work_database)?;
    // Per-run release tag: a published corpus is immutable, so an editor
    // release's pinned manifest keeps resolving to its own assets after
    // later corpus runs publish. The tag is derived, never caller-named —
    // the same sealed run always publishes under the same tag.
    let release_tag = format!("corpus-{}-{}", request.source_id, run_id);
    let bundle = BundleManifest {
        schema_version: 1,
        source_id: request.source_id.clone(),
        display_name: request.display_name.clone(),
        run_id: run_id.to_string(),
        release_tag: Some(release_tag.clone()),
        expected_dimensions: dimensions,
        expected_passage_count: passage_count,
        index_name: request.index_name.clone(),
        database_sha256: Some(database_sha256),
        bundle_key: request.bundle_key.clone(),
        assets,
    };
    let bundle_path = output_dir.join("bundle.json");
    let serialized = serde_json::to_vec_pretty(&bundle)
        .map_err(|error| McpToolError::internal(format!("bundle serialization failed: {error}")))?;
    hkask_mcp_server::server::write_contained(&bundle_path.to_string_lossy(), &serialized)?;
    // Round-trip through the production loader: the emitted file must
    // admit exactly as a later installation reads it.
    let reloaded = BundleManifest::load(&bundle_path).map_err(|error| {
        McpToolError::internal(format!(
            "the emitted bundle failed its own production loader: {error}"
        ))
    })?;
    if reloaded.bundle_key != request.bundle_key
        || reloaded.release_tag.as_deref() != Some(release_tag.as_str())
        || reloaded.expected_dimensions != dimensions
        || reloaded.expected_passage_count != passage_count
        || reloaded.index_name != request.index_name
        || reloaded.assets.len() != part_count + 2
    {
        return Err(McpToolError::internal(
            "the emitted bundle does not round-trip through its own loader",
        ));
    }

    let mut total_bytes = 0_u64;
    for asset in &reloaded.assets {
        total_bytes += fs::metadata(output_dir.join(&asset.name))
            .map_err(|error| {
                hkask_mcp_server::server::map_io_error(error, "Cannot measure a shipped asset")
            })?
            .len();
    }
    Ok(serde_json::json!({
        "output_dir": output_dir.display().to_string(),
        "bundle_manifest": bundle_path.display().to_string(),
        "source_id": request.source_id,
        "display_name": request.display_name,
        "run_id": run_id,
        "release_tag": release_tag,
        "database_parts": part_count,
        "assets": reloaded.assets.len(),
        "expected_dimensions": dimensions,
        "expected_passage_count": passage_count,
        "index_name": request.index_name,
        "total_bytes": total_bytes,
    }))
}

/// The (model, dimensions, passage-count) identity of the rekeyed copy,
/// read under the bundle key. Exactly one group must exist — the same
/// single-identity invariant admission enforces.
fn read_bundle_pins(
    database_path: &str,
    bundle_key: &str,
) -> Result<(String, usize, usize), McpToolError> {
    let database =
        hkask_storage::Database::open_read_only(database_path, bundle_key).map_err(|error| {
            McpToolError::failed_precondition(format!(
                "opening the rekeyed copy read-only under the bundle key failed: {error}"
            ))
        })?;
    let pool = database
        .sqlite_pool()
        .map_err(|error| McpToolError::internal(format!("bundle pin pool failed: {error}")))?;
    let driver = hkask_storage::SqliteDriver::new_labeled(pool, database_path);
    let rows = hkask_storage::database::DatabaseDriver::query(
        &driver,
        "SELECT model, dimensions, COUNT(*) FROM embeddings GROUP BY model, dimensions",
        &[],
    )
    .map_err(|error| McpToolError::internal(format!("bundle pin query failed: {error}")))?;
    if rows.len() != 1 {
        return Err(McpToolError::failed_precondition(format!(
            "expected exactly one model/dimension group in the rekeyed copy, found {}",
            rows.len()
        )));
    }
    let row = &rows[0];
    let model = row
        .get_str(0)
        .map_err(|error| McpToolError::internal(format!("bundle pin model read failed: {error}")))?
        .to_string();
    let dimensions = row.get_int(1).map_err(|error| {
        McpToolError::internal(format!("bundle pin dimensions read failed: {error}"))
    })?;
    let count = row.get_int(2).map_err(|error| {
        McpToolError::internal(format!("bundle pin count read failed: {error}"))
    })?;
    if dimensions <= 0 || count <= 0 {
        return Err(McpToolError::failed_precondition(
            "the rekeyed copy's embedding dimensions and passage count must be positive",
        ));
    }
    Ok((
        model,
        usize::try_from(dimensions)
            .map_err(|_| McpToolError::internal("dimensions exceed the platform's usize"))?,
        usize::try_from(count)
            .map_err(|_| McpToolError::internal("passage count exceeds the platform's usize"))?,
    ))
}

/// Split the rekeyed copy into hash-pinned parts of `BUNDLE_PART_BYTES`,
/// streaming through an 8 MiB buffer so a multi-GB database is never
/// held in memory. Part files are created lazily so a database ending
/// exactly on a part boundary never emits a trailing empty part.
fn split_into_parts(
    source: &Path,
    output_dir: &Path,
    source_id: &str,
) -> Result<Vec<BundleAsset>, McpToolError> {
    use std::io::Read;
    let io =
        |error: std::io::Error, what: &str| hkask_mcp_server::server::map_io_error(error, what);
    let mut source = fs::File::open(source)
        .map_err(|error| io(error, "Cannot open the rekeyed copy for splitting"))?;
    let mut assets: Vec<BundleAsset> = Vec::new();
    let mut part_index: usize = 0;
    let mut part: Option<hkask_mcp_server::server::ContainedWriter> = None;
    let mut hasher = Sha256::new();
    let mut written: usize = 0;
    let mut buffer = vec![0_u8; 8 * 1024 * 1024];
    loop {
        let read = source
            .read(&mut buffer)
            .map_err(|error| io(error, "Cannot read the rekeyed copy"))?;
        if read == 0 {
            break;
        }
        let mut remaining = &buffer[..read];
        while !remaining.is_empty() {
            if part.is_none() {
                part = Some(hkask_mcp_server::server::open_contained_for_write(
                    &output_dir
                        .join(format!("{source_id}.db.part-{part_index:03}"))
                        .to_string_lossy(),
                )?);
                hasher = Sha256::new();
                written = 0;
            }
            let space = BUNDLE_PART_BYTES - written;
            let take = remaining.len().min(space);
            let written_bytes = &remaining[..take];
            part.as_mut()
                .ok_or_else(|| McpToolError::internal("bundle part handle missing"))?
                .write_all(written_bytes)
                .map_err(|error| io(error, "Cannot write a bundle part"))?;
            hasher.update(written_bytes);
            written += take;
            remaining = &remaining[take..];
            if written == BUNDLE_PART_BYTES {
                assets.push(BundleAsset {
                    name: format!("{source_id}.db.part-{part_index:03}"),
                    sha256: format!("{:x}", hasher.finalize_reset()),
                });
                part_index += 1;
                part.take()
                    .ok_or_else(|| McpToolError::internal("bundle part handle missing"))?
                    .commit()?;
                if part_index >= BUNDLE_MAX_PARTS && !remaining.is_empty() {
                    return Err(McpToolError::failed_precondition(format!(
                        "the database exceeds the {BUNDLE_MAX_PARTS}-part shipping ceiling"
                    )));
                }
            }
        }
    }
    if let Some(part) = part.take() {
        part.commit()?;
        assets.push(BundleAsset {
            name: format!("{source_id}.db.part-{part_index:03}"),
            sha256: format!("{:x}", hasher.finalize_reset()),
        });
    } else if assets.is_empty() {
        return Err(McpToolError::failed_precondition(
            "the rekeyed copy is empty — refusing to ship an empty database",
        ));
    }
    if assets.len() > BUNDLE_MAX_PARTS {
        return Err(McpToolError::failed_precondition(format!(
            "the database exceeds the {BUNDLE_MAX_PARTS}-part shipping ceiling"
        )));
    }
    Ok(assets)
}

fn sha256_file(path: &Path) -> Result<String, McpToolError> {
    hkask_types::hashing::sha256_file(path)
        .map_err(|error| hkask_mcp_server::server::map_io_error(error, "Cannot hash file"))
}

fn build_representations(
    request: BuildChunkRepresentationsRequest,
) -> Result<serde_json::Value, McpToolError> {
    validate_request(&request)?;
    let output_dir = crate::path_safety::contain_for_write(&request.output_dir)?;
    if output_dir.exists() {
        return Err(McpToolError::invalid_argument(format!(
            "output_dir already exists: {}",
            output_dir.display()
        )));
    }
    let parent = output_dir
        .parent()
        .ok_or_else(|| McpToolError::invalid_argument("output_dir must have a parent directory"))?;
    fs::create_dir_all(parent).map_err(|error| {
        McpToolError::internal(format!(
            "cannot create output parent {}: {error}",
            parent.display()
        ))
    })?;
    let temporary = tempfile::Builder::new()
        .prefix("chunk-representations-")
        .tempdir_in(parent)
        .map_err(|error| {
            McpToolError::internal(format!("cannot create temporary output: {error}"))
        })?;

    let mut reference = Vec::new();
    let mut current = Vec::new();
    let mut children = Vec::new();
    let mut parents = Vec::new();
    let mut child_parent_map = Vec::new();
    let mut boilerplate_exclusion_reports = BTreeMap::new();
    let mut reconstructed = true;

    for accepted in &request.accepted_sources {
        let source = load_source(accepted)?;
        let (source, filter_report) = filter_source(accepted, &source)?;
        boilerplate_exclusion_reports.insert(accepted.source.clone(), filter_report);
        let built = build_source(&request, accepted, &source)?;
        reconstructed &= reconstructs(
            &built.reference,
            0,
            REFERENCE_MAX_WORDS,
            REFERENCE_SENTENCE_BOUNDARY,
            &source,
        ) && reconstructs(
            &built.current,
            request.current_policy.overlap_words,
            request.current_policy.max_words,
            &request.current_policy.sentence_boundary,
            &source,
        ) && reconstructs(
            &built.children,
            request.fine_policy.overlap_words,
            request.fine_policy.max_words,
            &request.fine_policy.sentence_boundary,
            &source,
        ) && reconstructs(
            &built.parents,
            request.parent_policy.overlap_words,
            request.parent_policy.max_words,
            &request.parent_policy.sentence_boundary,
            &source,
        );
        reference.extend(built.reference);
        current.extend(built.current);
        children.extend(built.children);
        parents.extend(built.parents);
        child_parent_map.extend(built.child_parent_map);
    }

    let accepted_names: BTreeSet<_> = request
        .accepted_sources
        .iter()
        .map(|source| source.source.clone())
        .collect();
    for (label, rows) in [
        ("reference", &reference),
        ("current", &current),
        ("fine children", &children),
        ("parents", &parents),
    ] {
        let represented: BTreeSet<_> = rows.iter().map(|row| row.source.clone()).collect();
        if represented != accepted_names {
            return Err(McpToolError::failed_precondition(format!(
                "{label} does not represent every accepted source"
            )));
        }
    }
    if !reconstructed {
        return Err(McpToolError::failed_precondition(
            "normalized source reconstruction failed",
        ));
    }

    let all_refs: Vec<_> = reference
        .iter()
        .chain(&current)
        .chain(&children)
        .chain(&parents)
        .map(|row| row.entity_ref.as_str())
        .collect();
    let unique_refs: BTreeSet<_> = all_refs.iter().copied().collect();
    if unique_refs.len() != all_refs.len() {
        return Err(McpToolError::failed_precondition(
            "representation entity_ref values are not globally unique",
        ));
    }

    let children_by_ref: BTreeMap<_, _> = children
        .iter()
        .map(|row| (row.entity_ref.as_str(), row.source.as_str()))
        .collect();
    let parents_by_ref: BTreeMap<_, _> = parents
        .iter()
        .map(|row| (row.entity_ref.as_str(), row.source.as_str()))
        .collect();
    if child_parent_map.len() != children.len()
        || child_parent_map
            .iter()
            .any(|mapping| !children_by_ref.contains_key(mapping.child_ref.as_str()))
    {
        return Err(McpToolError::failed_precondition(
            "every fine child must have exactly one child-parent map row",
        ));
    }
    for mapping in &child_parent_map {
        let child_source = children_by_ref
            .get(mapping.child_ref.as_str())
            .ok_or_else(|| {
                McpToolError::failed_precondition("child-parent map references an unknown child")
            })?;
        if mapping.parent_refs.is_empty() || *child_source != mapping.source {
            return Err(McpToolError::failed_precondition(
                "child and map sources disagree or a child has no parent",
            ));
        }
        for parent_ref in &mapping.parent_refs {
            let parent_source = parents_by_ref.get(parent_ref.as_str()).ok_or_else(|| {
                McpToolError::failed_precondition(format!(
                    "child-parent map references missing parent {parent_ref}"
                ))
            })?;
            if *parent_source != mapping.source {
                return Err(McpToolError::failed_precondition(
                    "child, map, and parent sources disagree",
                ));
            }
        }
    }

    let reference_artifact = write_jsonl(temporary.path(), "reference.jsonl", &reference)?;
    let current_artifact = write_jsonl(temporary.path(), "current.jsonl", &current)?;
    let children_artifact = write_jsonl(temporary.path(), "fine-children.jsonl", &children)?;
    let parents_artifact = write_jsonl(temporary.path(), "parents.jsonl", &parents)?;
    let map_artifact = write_jsonl(
        temporary.path(),
        "child-parent-map.jsonl",
        &child_parent_map,
    )?;

    let mut policies = BTreeMap::new();
    policies.insert(
        "reference",
        policy_manifest(
            REFERENCE_MIN_WORDS,
            REFERENCE_MAX_WORDS,
            0,
            REFERENCE_SENTENCE_BOUNDARY,
            "merge_backward_below_50_words",
        ),
    );
    policies.insert("current", shared_policy_manifest(&request.current_policy));
    policies.insert("fine", shared_policy_manifest(&request.fine_policy));
    policies.insert("parent", shared_policy_manifest(&request.parent_policy));
    let mut artifacts = BTreeMap::new();
    artifacts.insert("reference", reference_artifact);
    artifacts.insert("current", current_artifact);
    artifacts.insert("fine_children", children_artifact);
    artifacts.insert("parents", parents_artifact);
    artifacts.insert("child_parent_map", map_artifact);
    let manifest = RepresentationManifest {
        schema_version: 2,
        entity_ref_prefix: request.entity_ref_prefix,
        accepted_sources: request.accepted_sources,
        boilerplate_exclusion_reports,
        policies,
        artifacts,
        validation: ValidationReport {
            accepted_source_count: accepted_names.len(),
            boilerplate_filter_applied: true,
            unique_entity_refs: true,
            normalized_source_reconstruction: true,
            every_child_mapped: true,
            every_parent_exists: true,
            child_map_parent_sources_agree: true,
        },
    };
    let manifest_path = temporary.path().join("manifest.json");
    let mut file = fs::File::create(&manifest_path).map_err(|error| {
        McpToolError::internal(format!(
            "cannot create {}: {error}",
            manifest_path.display()
        ))
    })?;
    serde_json::to_writer_pretty(&mut file, &manifest)
        .map_err(|error| McpToolError::internal(format!("cannot serialize manifest: {error}")))?;
    file.write_all(b"\n")
        .map_err(|error| McpToolError::internal(format!("cannot finish manifest: {error}")))?;

    let temporary_path = temporary.path().to_path_buf();
    fs::rename(&temporary_path, &output_dir).map_err(|error| {
        McpToolError::internal(format!(
            "cannot publish {} as {}: {error}",
            temporary_path.display(),
            output_dir.display()
        ))
    })?;
    Ok(serde_json::json!({
        "manifest": output_dir.join("manifest.json"),
        "output_dir": output_dir,
        "accepted_sources": accepted_names.len(),
        "reference_rows": reference.len(),
        "current_rows": current.len(),
        "fine_child_rows": children.len(),
        "parent_rows": parents.len(),
        "map_rows": child_parent_map.len()
    }))
}

fn validate_request(request: &BuildChunkRepresentationsRequest) -> Result<(), McpToolError> {
    if request.accepted_sources.is_empty() {
        return Err(McpToolError::invalid_argument(
            "accepted_sources must not be empty",
        ));
    }
    if request.entity_ref_prefix.trim().is_empty() {
        return Err(McpToolError::invalid_argument(
            "entity_ref_prefix must not be blank",
        ));
    }
    let mut names = BTreeSet::new();
    for source in &request.accepted_sources {
        if source.source.trim().is_empty() || !names.insert(source.source.as_str()) {
            return Err(McpToolError::invalid_argument(
                "accepted source names must be nonblank and unique",
            ));
        }
        for (label, digest) in [
            ("raw_sha256", source.raw_sha256.as_str()),
            ("canonical_sha256", source.canonical_sha256.as_str()),
        ] {
            if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(McpToolError::invalid_argument(format!(
                    "{} has invalid {label}",
                    source.source
                )));
            }
        }
    }
    for (label, policy) in [
        ("current_policy", &request.current_policy),
        ("fine_policy", &request.fine_policy),
        ("parent_policy", &request.parent_policy),
    ] {
        ChunkConfig::new(
            policy.min_words,
            policy.max_words,
            policy.overlap_words,
            &policy.sentence_boundary,
        )
        .map_err(|error| McpToolError::invalid_argument(format!("invalid {label}: {error}")))?;
        if policy.sentence_boundary.trim().is_empty() {
            return Err(McpToolError::invalid_argument(format!(
                "{label}.sentence_boundary must not be blank"
            )));
        }
    }
    if request.fine_policy.max_words >= request.parent_policy.max_words {
        return Err(McpToolError::invalid_argument(
            "fine_policy.max_words must be smaller than parent_policy.max_words",
        ));
    }
    Ok(())
}

fn load_source(accepted: &AcceptedSource) -> Result<String, McpToolError> {
    // Contained reads: an accepted source outside the allowed roots is
    // refused before any byte is read or hashed. The raw file is only
    // hashed, so it is streamed rather than held (a raw PDF may exceed the
    // text read cap).
    let raw_path = crate::path_safety::contain_for_read(&accepted.raw_path)?;
    let raw_digest = sha256_file(&raw_path)?;
    if raw_digest != accepted.raw_sha256.to_ascii_lowercase() {
        return Err(McpToolError::failed_precondition(format!(
            "raw source hash changed for {}",
            accepted.source
        )));
    }
    let canonical = crate::path_safety::read_capped(
        &accepted.canonical_path,
        crate::path_safety::MAX_READ_BYTES,
    )?;
    if sha256_bytes(&canonical) != accepted.canonical_sha256.to_ascii_lowercase() {
        return Err(McpToolError::failed_precondition(format!(
            "canonical source hash changed for {}",
            accepted.source
        )));
    }
    let text = String::from_utf8(canonical).map_err(|error| {
        McpToolError::invalid_argument(format!(
            "canonical source {} is not UTF-8: {error}",
            accepted.canonical_path
        ))
    })?;
    if normalize_words(&text).is_empty() {
        return Err(McpToolError::failed_precondition(format!(
            "canonical source {} has no words",
            accepted.source
        )));
    }
    Ok(text)
}

fn filter_source(
    accepted: &AcceptedSource,
    source: &str,
) -> Result<(String, SourceFilterReport), McpToolError> {
    let filtered = filter_boilerplate_pages_with_report(source);
    let retained_signals = retained_boilerplate_signals(&filtered.text);
    if !retained_signals.is_empty() {
        return Err(McpToolError::failed_precondition(format!(
            "canonical source {} retains forbidden boilerplate after filtering: {}",
            accepted.source,
            retained_signals.join(", ")
        )));
    }
    if normalize_words(&filtered.text).is_empty() {
        return Err(McpToolError::failed_precondition(format!(
            "canonical source {} has no retained words after boilerplate filtering",
            accepted.source
        )));
    }
    let report = SourceFilterReport {
        input_words: filtered.input_words,
        retained_words: filtered.retained_words,
        exclusions: filtered
            .exclusions
            .into_iter()
            .map(|exclusion| SourceFilterExclusion {
                reason: exclusion.reason.to_string(),
                boundary_unit: exclusion.boundary_unit.to_string(),
                start: exclusion.start,
                end: exclusion.end,
                removed_words: exclusion.removed_words,
            })
            .collect(),
    };
    Ok((filtered.text, report))
}

fn build_source(
    request: &BuildChunkRepresentationsRequest,
    accepted: &AcceptedSource,
    source_text: &str,
) -> Result<SourceRepresentations, McpToolError> {
    let encoded_source = encode_source(&accepted.source);
    let provenance = provenance(accepted);
    let mut reference_chunks = shared_chunks(
        source_text,
        &format!("{}:reference:{encoded_source}", request.entity_ref_prefix),
        REFERENCE_MIN_WORDS,
        REFERENCE_MAX_WORDS,
        0,
        REFERENCE_SENTENCE_BOUNDARY,
    )?;
    merge_reference_tail(&mut reference_chunks);
    let reference = rows(accepted, &provenance, reference_chunks);
    let current = rows(
        accepted,
        &provenance,
        policy_chunks(
            source_text,
            &format!("{}:current:{encoded_source}", request.entity_ref_prefix),
            &request.current_policy,
        )?,
    );
    let child_chunks = policy_chunks(
        source_text,
        &format!("{}:fine:{encoded_source}", request.entity_ref_prefix),
        &request.fine_policy,
    )?;
    let parent_chunks = policy_chunks(
        source_text,
        &format!("{}:parent:{encoded_source}", request.entity_ref_prefix),
        &request.parent_policy,
    )?;
    let child_spans = spans(&child_chunks, request.fine_policy.overlap_words)?;
    let parent_spans = spans(&parent_chunks, request.parent_policy.overlap_words)?;
    let children = rows(accepted, &provenance, child_chunks);
    let parents = rows(accepted, &provenance, parent_chunks);
    let mut child_parent_map = Vec::with_capacity(children.len());
    for (child, child_span) in children.iter().zip(child_spans) {
        let parent_refs: Vec<_> = parents
            .iter()
            .zip(&parent_spans)
            .filter(|(_, parent_span)| {
                child_span.start < parent_span.end && parent_span.start < child_span.end
            })
            .map(|(parent, _)| parent.entity_ref.clone())
            .collect();
        if parent_refs.is_empty() {
            return Err(McpToolError::failed_precondition(format!(
                "fine child {} has no source-overlapping parent",
                child.entity_ref
            )));
        }
        child_parent_map.push(ChildParentRow {
            child_ref: child.entity_ref.clone(),
            source: accepted.source.clone(),
            parent_refs,
            provenance: provenance.clone(),
        });
    }
    Ok(SourceRepresentations {
        reference,
        current,
        children,
        parents,
        child_parent_map,
    })
}

fn policy_chunks(
    text: &str,
    prefix: &str,
    policy: &ChunkPolicyParams,
) -> Result<Vec<TextChunk>, McpToolError> {
    shared_chunks(
        text,
        prefix,
        policy.min_words,
        policy.max_words,
        policy.overlap_words,
        &policy.sentence_boundary,
    )
}

fn shared_chunks(
    text: &str,
    prefix: &str,
    min_words: usize,
    max_words: usize,
    overlap_words: usize,
    sentence_boundary: &str,
) -> Result<Vec<TextChunk>, McpToolError> {
    let config = ChunkConfig::new(min_words, max_words, overlap_words, sentence_boundary)
        .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
    Ok(chunk_text_with_config(text, prefix, config).chunks)
}

fn merge_reference_tail(chunks: &mut Vec<TextChunk>) {
    let should_merge = chunks.len() > 1
        && chunks
            .last()
            .is_some_and(|chunk| word_count(&chunk.text) < REFERENCE_MIN_WORDS);
    if !should_merge {
        return;
    }
    if let Some(last) = chunks.pop() {
        if let Some(previous) = chunks.last_mut() {
            previous.text.push(' ');
            previous.text.push_str(&last.text);
        }
    }
}

fn rows(
    accepted: &AcceptedSource,
    provenance: &Provenance,
    chunks: Vec<TextChunk>,
) -> Vec<RepresentationRow> {
    chunks
        .into_iter()
        .map(|chunk| RepresentationRow {
            entity_ref: chunk.entity_ref,
            source: accepted.source.clone(),
            word_count: word_count(&chunk.text),
            text: chunk.text,
            provenance: provenance.clone(),
        })
        .collect()
}

fn spans(chunks: &[TextChunk], overlap_words: usize) -> Result<Vec<WordSpan>, McpToolError> {
    let mut result = Vec::with_capacity(chunks.len());
    let mut previous_end = 0usize;
    for (index, chunk) in chunks.iter().enumerate() {
        let start = if index == 0 {
            0
        } else {
            previous_end.checked_sub(overlap_words).ok_or_else(|| {
                McpToolError::failed_precondition("chunk overlap exceeds previous passage")
            })?
        };
        let end = start.saturating_add(word_count(&chunk.text));
        result.push(WordSpan { start, end });
        previous_end = end;
    }
    Ok(result)
}

fn reconstructs(
    rows: &[RepresentationRow],
    overlap_words: usize,
    max_words: usize,
    sentence_boundary: &str,
    source: &str,
) -> bool {
    let mut reconstructed: Vec<&str> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let words: Vec<_> = row.text.split_whitespace().collect();
        if index == 0 {
            reconstructed.extend(words);
            continue;
        }
        if words.len() < overlap_words || reconstructed.len() < overlap_words {
            return false;
        }
        if reconstructed[reconstructed.len() - overlap_words..] != words[..overlap_words] {
            return false;
        }
        reconstructed.extend(&words[overlap_words..]);
    }
    reconstructed.join(" ") == normalize_chunk_words(source, max_words, sentence_boundary)
}

fn policy_manifest(
    min_words: usize,
    max_words: usize,
    overlap_words: usize,
    sentence_boundary: &str,
    final_remainder: &'static str,
) -> PolicyManifest {
    PolicyManifest {
        engine: "hkask_memory::text_chunking::chunk_text_with_config",
        word_unit: "unicode_whitespace_delimited",
        boundary_preference: "structural_then_sentence_then_hard_max",
        final_remainder,
        min_words,
        max_words,
        overlap_words,
        sentence_boundary: sentence_boundary.to_string(),
    }
}

fn shared_policy_manifest(policy: &ChunkPolicyParams) -> PolicyManifest {
    policy_manifest(
        policy.min_words,
        policy.max_words,
        policy.overlap_words,
        &policy.sentence_boundary,
        "retain",
    )
}

fn write_jsonl<T: Serialize>(
    directory: &Path,
    filename: &str,
    rows: &[T],
) -> Result<Artifact, McpToolError> {
    let path = directory.join(filename);
    let mut file = fs::File::create(&path).map_err(|error| {
        McpToolError::internal(format!("cannot create {}: {error}", path.display()))
    })?;
    for row in rows {
        serde_json::to_writer(&mut file, row).map_err(|error| {
            McpToolError::internal(format!("cannot serialize {filename}: {error}"))
        })?;
        file.write_all(b"\n")
            .map_err(|error| McpToolError::internal(format!("cannot write {filename}: {error}")))?;
    }
    file.flush()
        .map_err(|error| McpToolError::internal(format!("cannot flush {filename}: {error}")))?;
    let bytes = fs::read(&path).map_err(|error| {
        McpToolError::internal(format!("cannot hash {}: {error}", path.display()))
    })?;
    Ok(Artifact {
        path: filename.to_string(),
        sha256: sha256_bytes(&bytes),
        rows: rows.len(),
    })
}

fn provenance(source: &AcceptedSource) -> Provenance {
    Provenance {
        raw_path: source.raw_path.clone(),
        raw_sha256: source.raw_sha256.to_ascii_lowercase(),
        canonical_path: source.canonical_path.clone(),
        canonical_sha256: source.canonical_sha256.to_ascii_lowercase(),
        canonical_normalization:
            "filter_boilerplate_then_sanitize_c0_split_whitespace_join_single_space".into(),
    }
}

fn sha256_bytes(bytes: &[u8]) -> String {
    hkask_types::hashing::sha256_bytes(bytes)
}

fn normalize_words(text: &str) -> String {
    sanitize_text(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn encode_source(source: &str) -> String {
    let mut encoded = String::from("utf8-");
    for byte in source.as_bytes() {
        encoded.push_str(&format!("{byte:02x}"));
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconstructs_handles_oversized_url_and_hash_tokens() {
        let long_url = "https://raw.githubusercontent.com/nostr-protocol/nips/master/very-long-specification-path-exceeding-sixty-four-characters.md";
        let long_hash = "82b96c8f795c85ae4ce368077ec70f8b57918069b1f3a68cf361bfa243996af1";
        let mut words: Vec<String> = (0..180).map(|i| format!("word{i}")).collect();
        words[10] = long_url.to_string();
        words[90] = long_hash.to_string();
        let source = format!("{}.", words.join(" "));

        let policy = ChunkPolicyParams {
            min_words: 20,
            max_words: 120,
            overlap_words: 48,
            sentence_boundary: ".!?".to_string(),
        };
        let chunks = policy_chunks(&source, "corpus:test::current:demo", &policy).unwrap();
        let accepted = AcceptedSource {
            source: "demo.md".to_string(),
            raw_path: "/tmp/demo.md".to_string(),
            raw_sha256: "0".repeat(64),
            canonical_path: "/tmp/demo.md.txt".to_string(),
            canonical_sha256: "0".repeat(64),
        };
        let prov = provenance(&accepted);
        let built = rows(&accepted, &prov, chunks);
        assert!(reconstructs(
            &built,
            policy.overlap_words,
            policy.max_words,
            &policy.sentence_boundary,
            &source,
        ));
    }
    use rmcp::handler::server::wrapper::Parameters;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn server() -> CorpusServer {
        crate::helpers::corpus_test_server(Arc::new(crate::helpers::NoInference(
            "representation construction must not invoke inference",
        )))
    }

    fn fixture() -> anyhow::Result<(tempfile::TempDir, BuildChunkRepresentationsRequest)> {
        let root = std::env::current_dir()?.join("target/chunk-calibration-test");
        fs::create_dir_all(&root)?;
        let directory = tempfile::tempdir_in(root)?;
        let canonical = directory.path().join("source-a.txt");
        let text = (1..=230)
            .map(|index| {
                if index % 20 == 0 {
                    format!("word{index}.")
                } else {
                    format!("word{index}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        fs::write(&canonical, text)?;
        let digest = sha256_bytes(&fs::read(&canonical)?);
        let request = BuildChunkRepresentationsRequest {
            accepted_sources: vec![AcceptedSource {
                source: "source-a.txt".into(),
                raw_path: canonical.to_string_lossy().into_owned(),
                raw_sha256: digest.clone(),
                canonical_path: canonical.to_string_lossy().into_owned(),
                canonical_sha256: digest,
            }],
            output_dir: directory
                .path()
                .join("representations")
                .to_string_lossy()
                .into_owned(),
            entity_ref_prefix: "calibration:test".into(),
            current_policy: ChunkPolicyParams {
                min_words: 40,
                max_words: 80,
                overlap_words: 10,
                sentence_boundary: ".!?".into(),
            },
            fine_policy: ChunkPolicyParams {
                min_words: 15,
                max_words: 30,
                overlap_words: 0,
                sentence_boundary: ".!?".into(),
            },
            parent_policy: ChunkPolicyParams {
                min_words: 50,
                max_words: 100,
                overlap_words: 0,
                sentence_boundary: ".!?".into(),
            },
        };
        Ok((directory, request))
    }

    /// expect: the public tool publishes all three source-faithful policies and a complete map.
    #[tokio::test]
    async fn builds_and_validates_all_representations() -> anyhow::Result<()> {
        let (_directory, request) = fixture()?;
        let output_dir = PathBuf::from(&request.output_dir);
        let response = server()
            .corpus_build_chunk_representations(Parameters(request))
            .await?;
        let response: serde_json::Value = serde_json::from_str(&response)?;
        let content = hkask_types::tool_response::unwrap_tool_envelope(response);
        assert_eq!(content["accepted_sources"], 1);
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(output_dir.join("manifest.json"))?)?;
        assert_eq!(manifest["policies"]["reference"]["max_words"], 100);
        assert_eq!(manifest["policies"]["reference"]["overlap_words"], 0);
        assert_eq!(
            manifest["validation"]["normalized_source_reconstruction"],
            true
        );
        let child_count = manifest["artifacts"]["fine_children"]["rows"]
            .as_u64()
            .ok_or_else(|| anyhow::anyhow!("missing child count"))?;
        assert_eq!(
            manifest["artifacts"]["child_parent_map"]["rows"],
            child_count
        );
        let reference: Vec<RepresentationRow> =
            fs::read_to_string(output_dir.join("reference.jsonl"))?
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
        assert_eq!(
            reference
                .iter()
                .map(|row| row.word_count)
                .collect::<Vec<_>>(),
            vec![100, 130],
            "the final 30-word reference remainder must merge backward"
        );
        let children: Vec<RepresentationRow> =
            fs::read_to_string(output_dir.join("fine-children.jsonl"))?
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
        let parents: Vec<RepresentationRow> = fs::read_to_string(output_dir.join("parents.jsonl"))?
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        let mappings: Vec<ChildParentRow> =
            fs::read_to_string(output_dir.join("child-parent-map.jsonl"))?
                .lines()
                .map(serde_json::from_str)
                .collect::<Result<_, _>>()?;
        let parent_sources: BTreeMap<_, _> = parents
            .iter()
            .map(|row| (row.entity_ref.as_str(), row.source.as_str()))
            .collect();
        assert_eq!(children.len(), mappings.len());
        for child in &children {
            let mapping = mappings
                .iter()
                .find(|mapping| mapping.child_ref == child.entity_ref)
                .ok_or_else(|| anyhow::anyhow!("child is not mapped"))?;
            assert_eq!(mapping.source, child.source);
            assert!(!mapping.parent_refs.is_empty());
            for parent_ref in &mapping.parent_refs {
                assert_eq!(
                    parent_sources.get(parent_ref.as_str()),
                    Some(&child.source.as_str())
                );
            }
        }
        assert!(children.iter().all(|row| {
            row.provenance.raw_sha256 == row.provenance.canonical_sha256
                && row.provenance.canonical_normalization
                    == "filter_boilerplate_then_sanitize_c0_split_whitespace_join_single_space"
        }));
        Ok(())
    }

    /// expect: calibration compares retrieval policies over the same furniture-filtered source view used by production chunking.
    /// [P3] Motivating: retrieval calibration selects a policy for substantive source knowledge rather than book furniture.
    /// [P1] Constraining: every removed source range remains reviewable in the sealed manifest.
    /// [P4] Constraining: every representation must reconstruct the filtered view before publication.
    /// pre: accepted canonical text contains bounded page front matter and an inline promotional call to action
    /// post: all policy artifacts exclude those spans and the manifest reconciles their source-level exclusions
    #[tokio::test]
    async fn calibration_filters_source_furniture_before_every_representation() -> anyhow::Result<()>
    {
        let (_directory, mut request) = fixture()?;
        let accepted = request
            .accepted_sources
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("fixture source missing"))?;
        let canonical = PathBuf::from(&accepted.canonical_path);
        let body = "Chapter 1\nSubstantive analysis explains how retrieval evidence supports a decision while preserving its source identity. ".repeat(80);
        let formatting_artifact = format!("\\uparrow {}\\q�", "\\qquad ".repeat(20));
        let source = format!(
            "A USEFUL BOOK\nJANE AUTHOR\u{000c}OceanofPDF.com Page 160 {body}Thanks for reading Example Research! Subscribe for free to receive new posts and support my work. Subscribe now\n{formatting_artifact}\n{body}"
        );
        fs::write(&canonical, source)?;
        let digest = sha256_bytes(&fs::read(&canonical)?);
        accepted.raw_sha256 = digest.clone();
        accepted.canonical_sha256 = digest;

        let output_dir = PathBuf::from(&request.output_dir);
        server()
            .corpus_build_chunk_representations(Parameters(request))
            .await?;

        for artifact in [
            "reference.jsonl",
            "current.jsonl",
            "fine-children.jsonl",
            "parents.jsonl",
        ] {
            let text = fs::read_to_string(output_dir.join(artifact))?;
            assert!(!text.contains("A USEFUL BOOK"), "{artifact}");
            assert!(!text.contains("Thanks for reading"), "{artifact}");
            assert!(!text.contains("OceanofPDF.com"), "{artifact}");
            assert!(!text.contains("Subscribe now"), "{artifact}");
            assert!(!text.contains("\\qquad"), "{artifact}");
            assert!(text.contains("Substantive analysis"), "{artifact}");
        }
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(output_dir.join("manifest.json"))?)?;
        let report = &manifest["boilerplate_exclusion_reports"]["source-a.txt"];
        assert!(report["input_words"].as_u64().is_some());
        assert!(report["retained_words"].as_u64().is_some());
        assert_eq!(report["exclusions"].as_array().map(Vec::len), Some(5));
        assert_eq!(manifest["validation"]["boilerplate_filter_applied"], true);
        Ok(())
    }

    /// expect: reconstruction applies the same C0 sanitization as every emitted chunk policy.
    #[tokio::test]
    async fn reconstruction_matches_shared_c0_sanitization() -> anyhow::Result<()> {
        let (_directory, mut request) = fixture()?;
        let accepted = request
            .accepted_sources
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("fixture source missing"))?;
        let canonical = PathBuf::from(&accepted.canonical_path);
        let text = fs::read_to_string(&canonical)?.replace("word100", "word100\u{2}µ");
        fs::write(&canonical, text)?;
        let digest = sha256_bytes(&fs::read(&canonical)?);
        accepted.raw_sha256 = digest.clone();
        accepted.canonical_sha256 = digest;

        let output_dir = PathBuf::from(&request.output_dir);
        server()
            .corpus_build_chunk_representations(Parameters(request))
            .await?;
        let reference = fs::read_to_string(output_dir.join("reference.jsonl"))?;
        assert!(!reference.contains('\u{2}'));
        let rows: Vec<RepresentationRow> = reference
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<_, _>>()?;
        assert!(
            rows.iter()
                .map(|row| row.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .contains("word100 µ")
        );
        let row = rows
            .first()
            .ok_or_else(|| anyhow::anyhow!("reference row missing"))?;
        assert_eq!(
            row.provenance.canonical_normalization,
            "filter_boilerplate_then_sanitize_c0_split_whitespace_join_single_space"
        );
        Ok(())
    }

    /// expect: changed accepted-source bytes fail before any representation directory is published.
    #[tokio::test]
    async fn rejects_changed_source_identity_without_residue() -> anyhow::Result<()> {
        let (_directory, mut request) = fixture()?;
        request
            .accepted_sources
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("fixture source missing"))?
            .canonical_sha256 = "0".repeat(64);
        let output_dir = PathBuf::from(&request.output_dir);
        let error = server()
            .corpus_build_chunk_representations(Parameters(request))
            .await
            .expect_err("changed source hash must fail");
        assert!(error.to_string().contains("canonical source hash changed"));
        assert!(!output_dir.exists());
        Ok(())
    }

    /// Build a sealed calibration run under the server-resolved passphrase:
    /// `fine.db` with one embedding, a representations manifest, and a run
    /// identity pinning both digests — the shape `corpus_export_bundle`
    /// consumes.
    fn sealed_run(directory: &Path) -> anyhow::Result<PathBuf> {
        // Seed the process-wide test passphrase BEFORE resolving it — the
        // OnceLock is set by `server()`, but this fixture resolves first.
        crate::helpers::seed_test_passphrase();
        let run_dir = directory.join("run");
        fs::create_dir_all(run_dir.join("representations"))?;
        let passphrase = crate::helpers::resolve_corpus_passphrase()?;
        let database = run_dir.join("fine.db").display().to_string();
        let entity = "calibration:fixture:sealed-v1:fine:utf8-666978747572652e747874:0";
        let mut vector = vec![0.0; hkask_storage::embedding_dim()];
        vector[0] = 1.0;
        {
            let store = hkask_memory::MemoryStore::open(
                &hkask_storage::DatabaseRegistry::new(),
                &database,
                &passphrase,
                hkask_storage::embedding_dim(),
            )?;
            store.store(hkask_storage::HMem::new_fixture(
                entity,
                "text",
                serde_json::json!("export fixture passage"),
                hkask_types::WebID::new(),
            ))?;
            store.store_embedding(
                entity,
                &vector,
                "test-model",
                Some("export fixture passage"),
            )?;
        }
        {
            let handle = hkask_storage::open_database_with_registry(
                &hkask_storage::DatabaseRegistry::new(),
                &database,
                &passphrase,
            )?;
            handle
                .sqlite_pool()?
                .get()?
                .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        }
        for suffix in [".maintenance-lock", "-wal", "-shm"] {
            let sidecar = run_dir.join(format!("fine.db{suffix}"));
            if sidecar.exists() {
                fs::remove_file(sidecar)?;
            }
        }
        let manifest = serde_json::json!({
            "schema_version": 2,
            "entity_ref_prefix": "calibration:fixture:sealed-v1",
            "boilerplate_exclusion_reports": {
                "fixture.txt": {"input_words": 3, "retained_words": 3, "exclusions": []}
            },
            "validation": {"accepted_source_count": 1, "boilerplate_filter_applied": true}
        });
        fs::write(
            run_dir.join("representations").join("manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        let identity = serde_json::json!({
            "schema_version": 3,
            "run_id": "a".repeat(64),
            "indexes": {"fine": sha256_of(&run_dir.join("fine.db"))?},
            "representations_manifest_sha256": sha256_of(
                &run_dir.join("representations").join("manifest.json")
            )?,
            "actual_embedding_model": "test-model",
        });
        fs::write(
            run_dir.join("run-identity.json"),
            serde_json::to_vec_pretty(&identity)?,
        )?;
        Ok(run_dir)
    }

    /// Export fixtures live inside an allowed root (the crate's ignored
    /// target dir): run_dir and output_dir are contained.
    fn export_fixture() -> anyhow::Result<tempfile::TempDir> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/export-bundle-test");
        fs::create_dir_all(&root)?;
        Ok(tempfile::tempdir_in(root)?)
    }

    fn sha256_of(path: &Path) -> anyhow::Result<String> {
        Ok(super::sha256_file(path)?)
    }

    fn export_request(run_dir: &Path, output_dir: &Path) -> ExportBundleRequest {
        ExportBundleRequest {
            run_dir: run_dir.display().to_string(),
            output_dir: output_dir.display().to_string(),
            source_id: "test-corpus".to_string(),
            display_name: "Test corpus (fine)".to_string(),
            index_name: "fine".to_string(),
            bundle_key: "test-bundle-key-1234".to_string(),
        }
    }

    /// expect: A bundle written before `index_name` was recorded loads with
    /// the exporter's only historical index, `"fine"`.
    #[test]
    fn legacy_bundle_without_index_name_defaults_to_fine() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let bundle_path = directory.path().join("legacy-bundle.json");
        fs::write(
            &bundle_path,
            br#"{
                "schema_version": 1,
                "source_id": "legacy-corpus",
                "display_name": "Legacy corpus",
                "run_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "expected_dimensions": 1024,
                "expected_passage_count": 1,
                "bundle_key": "legacy-bundle-key",
                "assets": [{"name": "legacy-corpus.db.part-000", "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}]
            }"#,
        )?;
        let bundle = BundleManifest::load(&bundle_path)?;
        assert_eq!(bundle.index_name, "fine");
        Ok(())
    }

    /// expect: A sealed-run child that is a symlink out of the run directory
    /// is refused before it is hashed or read.
    #[cfg(unix)]
    #[tokio::test]
    async fn export_refuses_a_symlinked_child_outside_the_run() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let outside = directory.path().join("outside.db");
        fs::write(&outside, b"outside")?;
        fs::remove_file(run_dir.join("fine.db"))?;
        std::os::unix::fs::symlink(&outside, run_dir.join("fine.db"))?;
        let output_dir = directory.path().join("package");
        let error = server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await
            .expect_err("escaping symlink must be refused");
        assert!(
            error.message.contains("escapes the run directory"),
            "{error}"
        );
        Ok(())
    }

    /// expect: "A sealed run exports to a hash-pinned, bundle-keyed package
    /// without touching the sealed run." [P8]
    #[tokio::test]
    async fn export_bundle_ships_a_verified_package() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let sealed_digest = sha256_of(&run_dir.join("fine.db"))?;
        let output_dir = directory.path().join("package");
        let response = server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await?;
        let envelope: serde_json::Value = serde_json::from_str(&response)?;
        let result = envelope
            .get("content")
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("tool response missing its content envelope"))?;
        assert_eq!(
            result["expected_dimensions"],
            hkask_storage::embedding_dim()
        );
        assert_eq!(result["expected_passage_count"], 1);
        assert_eq!(result["database_parts"], 1);
        assert_eq!(result["index_name"], "fine");

        let bundle = BundleManifest::load(&output_dir.join("bundle.json"))?;
        assert_eq!(bundle.bundle_key, "test-bundle-key-1234");
        assert_eq!(bundle.source_id, "test-corpus");
        assert_eq!(bundle.index_name, "fine");
        assert_eq!(
            bundle.release_tag.as_deref(),
            Some(format!("corpus-test-corpus-{}", "a".repeat(64)).as_str())
        );
        assert_eq!(bundle.assets.len(), 3);
        assert_eq!(bundle.assets[0].name, "test-corpus.db.part-000");

        // The parts reassemble to a database that opens under the BUNDLE key
        // (never the machine passphrase) and carries the pinned identity.
        let reassembled = directory.path().join("reassembled.db");
        let mut assembled = Vec::new();
        assembled.extend(fs::read(output_dir.join("test-corpus.db.part-000"))?);
        fs::write(&reassembled, &assembled)?;
        hkask_storage::verify_database_key(
            &reassembled.display().to_string(),
            "test-bundle-key-1234",
        )?;
        let (model, dimensions, count) =
            read_bundle_pins(&reassembled.display().to_string(), "test-bundle-key-1234")?;
        assert_eq!(model, "test-model");
        assert_eq!(dimensions, hkask_storage::embedding_dim());
        assert_eq!(count, 1);

        // The sealed run is untouched and no work residue remains.
        assert_eq!(sha256_of(&run_dir.join("fine.db"))?, sealed_digest);
        assert!(!output_dir.join(".export-work").exists());
        Ok(())
    }

    /// expect: "A source_id that cannot appear in a publishable release tag is
    /// refused at the input boundary, before any export work." [P8]
    #[tokio::test]
    async fn export_bundle_rejects_an_unpublishable_source_id() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let output_dir = directory.path().join("package");
        let long_source_id = "a".repeat(29);
        for bad in ["bad:source", long_source_id.as_str()] {
            let mut request = export_request(&run_dir, &output_dir);
            request.source_id = bad.to_string();
            let error = server()
                .corpus_export_bundle(Parameters(request))
                .await
                .expect_err("an unpublishable source_id must be refused");
            assert!(
                error.to_string().contains("release tag"),
                "{bad:?}: {error}"
            );
        }
        Ok(())
    }

    /// expect: "A pre-existing child symlink in the output directory cannot
    /// redirect a bundle part outside the allowed roots." [P4]
    #[cfg(unix)]
    #[tokio::test]
    async fn export_bundle_refuses_symlinked_part_destination() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let output_dir = directory.path().join("package");
        fs::create_dir_all(&output_dir)?;
        let outside = tempfile::tempdir()?;
        let escaped = outside.path().join("escaped.db");
        std::os::unix::fs::symlink(&escaped, output_dir.join("test-corpus.db.part-000"))?;

        let error = server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await
            .expect_err("a symlinked part destination must be refused");
        assert!(
            error.to_string().contains("symlink") || error.to_string().contains("escapes"),
            "unexpected error: {error}"
        );
        assert!(
            !escaped.exists(),
            "the export must not write through the symlinked part"
        );
        Ok(())
    }

    /// expect: "A run whose database no longer matches its seal fails before
    /// any package artifact is emitted." [P8]
    #[tokio::test]
    async fn export_bundle_rejects_a_tampered_run() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let mut tampered = fs::read(&run_dir.join("fine.db"))?;
        tampered.push(0);
        fs::write(run_dir.join("fine.db"), tampered)?;
        let output_dir = directory.path().join("package");
        let error = server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await
            .expect_err("a tampered run must fail the seal check");
        assert!(
            error
                .to_string()
                .contains("does not match the run identity"),
            "{error}"
        );
        assert!(!output_dir.join("bundle.json").exists());
        Ok(())
    }

    /// expect: "An existing bundle is never silently overwritten." [P8]
    #[tokio::test]
    async fn export_bundle_refuses_to_overwrite_an_existing_bundle() -> anyhow::Result<()> {
        let directory = export_fixture()?;
        let run_dir = sealed_run(directory.path())?;
        let output_dir = directory.path().join("package");
        server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await?;
        let error = server()
            .corpus_export_bundle(Parameters(export_request(&run_dir, &output_dir)))
            .await
            .expect_err("a second export into the same dir must refuse");
        assert!(
            error.to_string().contains("refusing to overwrite"),
            "{error}"
        );
        Ok(())
    }

    /// CORP-2: the read-only inventory tool must not change the database
    /// bytes or create WAL/maintenance sidecars.
    #[test]
    fn embedding_inventory_leaves_the_database_bytes_unchanged() -> anyhow::Result<()> {
        crate::helpers::seed_test_passphrase();
        let root = std::path::Path::new("target/test-corpus-readonly-inventory");
        std::fs::create_dir_all(root)?;
        let scratch = tempfile::tempdir_in(root)?;
        let db_path = scratch.path().join("memory.db");
        let passphrase = crate::helpers::resolve_corpus_passphrase()?;
        let dim = hkask_storage::embedding_dim();
        {
            let store = hkask_memory::MemoryStore::open(
                &hkask_storage::DatabaseRegistry::new(),
                db_path.to_string_lossy().as_ref(),
                &passphrase,
                dim,
            )?;
            store.store_embedding(
                "corpus:test:doc1",
                &vec![0.1; dim],
                "test-model",
                Some("passage"),
            )?;
        }
        for suffix in ["-wal", "-shm", ".maintenance-lock"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", db_path.display()));
        }
        let before = std::fs::read(&db_path)?;

        let chunks = scratch.path().join("chunks.jsonl");
        std::fs::write(&chunks, "{\"entity_ref\":\"corpus:test:doc1\"}\n")?;
        let result = embedding_inventory(EmbeddingInventoryRequest {
            chunks_jsonl: chunks.to_string_lossy().into_owned(),
            db_path: db_path.to_string_lossy().into_owned(),
            expected_model: "test-model".into(),
        })?;
        assert_eq!(result["complete"], true);

        let after = std::fs::read(&db_path)?;
        assert_eq!(
            before, after,
            "read-only inventory must not change DB bytes"
        );
        // A live read-only open may create SQLite's own WAL/SHM sidecars;
        // it must never create the maintenance lease or inventory state.
        assert!(
            !std::path::Path::new(&format!("{}.maintenance-lock", db_path.display())).exists(),
            "read-only inventory must not take the maintenance lease"
        );
        Ok(())
    }
}
