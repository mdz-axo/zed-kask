//! Gallery tools — organize, search, find-similar, refresh, describe, analyze, faces, timeline.
use crate::*;

pub const ANALYSIS_PIPELINES: [&str; 5] = ["faces", "objects", "colors", "composition", "scene"];
/// Every tag type the index holds: the two researcher kinds and the five the
/// analysis pipelines write. `gallery_search`'s `tag_types` filter is this set.
pub const TAG_TYPES: [&str; 7] = [
    "tag",
    "note",
    "face",
    "object",
    "color",
    "composition",
    "caption",
];
/// Search result bounds shared by both search modes.
const MAX_SEARCH_RESULTS: usize = 100;
/// Default result count for tag search.
const TAG_SEARCH_DEFAULT_LIMIT: usize = 10;
/// Default result count for semantic search.
const SEMANTIC_SEARCH_DEFAULT_LIMIT: usize = 5;
/// Default minimum cosine similarity for semantic search.
const DEFAULT_MIN_SIMILARITY: f64 = 0.3;
// Face detection/identification is never implied by generic analysis or auto-analysis.
const DEFAULT_ANALYSIS_PIPELINES: [&str; 4] = ["objects", "colors", "composition", "scene"];

pub use hkask_media::wire::{
    GalleryAnnotationCreateRequest, GalleryAnnotationDeleteRequest, GalleryAnnotationListRequest,
    GalleryAnnotationUpdateRequest, GalleryAssetWireRow, GalleryListAssetsResponse,
};

fn validate_annotation_value(value: &str) -> Result<(), McpToolError> {
    if value.trim().is_empty() || value.len() > 4096 {
        return Err(McpToolError::invalid_argument(
            "annotation value must be nonblank and at most 4096 UTF-8 bytes",
        ));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum AnalysisTarget {
    New,
    Indices(Vec<usize>),
}

fn validate_analysis_pipelines(
    pipelines: Option<Vec<String>>,
) -> Result<Vec<String>, McpToolError> {
    let pipelines =
        pipelines.unwrap_or_else(|| DEFAULT_ANALYSIS_PIPELINES.map(String::from).to_vec());
    if pipelines.is_empty() {
        return Err(McpToolError::invalid_argument(
            "pipelines must contain at least one pipeline",
        ));
    }
    for pipeline in &pipelines {
        if pipeline.trim().is_empty() {
            return Err(McpToolError::invalid_argument(
                "pipeline names must not be empty",
            ));
        }
        if !ANALYSIS_PIPELINES.contains(&pipeline.as_str()) {
            return Err(McpToolError::invalid_argument(format!(
                "unknown pipeline '{pipeline}': must be one of {}",
                ANALYSIS_PIPELINES.join(", ")
            )));
        }
    }
    Ok(pipelines)
}

fn validate_analysis_target(
    mode: &str,
    image_indices: Option<Vec<usize>>,
    image_count: usize,
    max_images: usize,
) -> Result<AnalysisTarget, McpToolError> {
    // The vocabulary first: an unknown mode is reported as that, whatever
    // else is wrong with the request.
    require_one_of("mode", mode, &ANALYZE_MODES)?;
    if max_images == 0 {
        return Err(McpToolError::invalid_argument(
            "max_images must be greater than zero",
        ));
    }
    match mode {
        "new" => {
            if image_indices.is_some() {
                return Err(McpToolError::invalid_argument(
                    "image_indices is only valid when mode is 'selection'",
                ));
            }
            Ok(AnalysisTarget::New)
        }
        "all" => {
            if image_indices.is_some() {
                return Err(McpToolError::invalid_argument(
                    "image_indices is only valid when mode is 'selection'",
                ));
            }
            Ok(AnalysisTarget::Indices(
                (0..image_count).take(max_images).collect(),
            ))
        }
        "selection" => {
            let indices = image_indices.ok_or_else(|| {
                McpToolError::invalid_argument("image_indices is required when mode is 'selection'")
            })?;
            if indices.len() > max_images {
                return Err(McpToolError::invalid_argument(format!(
                    "selection contains {} indices but max_images is {max_images}; increase max_images or submit a smaller selection",
                    indices.len()
                )));
            }
            if let Some(index) = indices.iter().find(|index| **index >= image_count) {
                return Err(McpToolError::invalid_argument(format!(
                    "image index {index} is out of range for gallery with {image_count} assets"
                )));
            }
            let mut seen = std::collections::HashSet::new();
            let deduplicated = indices
                .into_iter()
                .filter(|index| seen.insert(*index))
                .collect();
            Ok(AnalysisTarget::Indices(deduplicated))
        }
        other => Err(require_one_of("mode", other, &ANALYZE_MODES)
            .err()
            .unwrap_or_else(|| {
                McpToolError::internal(format!(
                    "analysis mode '{other}' is enumerated but has no handler"
                ))
            })),
    }
}

/// The refresh analysis selection: this scan's newly added, changed, or
/// restored records first, then every active asset still marked
/// `metadata_stale` (organize's `auto_analyze=false`, a prior `max_images`
/// truncation, or a provider failure leaves these behind), deduplicated by
/// stable asset id and bounded by `max_images`. Returns the bounded
/// selection and the total candidate count so the response can report what
/// the bound left pending.
fn refresh_analysis_selection(
    reconciled: &crate::gallery::ReconcileResult,
    active_assets: &[crate::gallery::ImageRecord],
    max_images: usize,
) -> (Vec<crate::gallery::ImageRecord>, usize) {
    let mut seen = std::collections::HashSet::new();
    let candidates = reconciled
        .analysis_assets
        .iter()
        .chain(active_assets.iter().filter(|asset| asset.metadata_stale))
        .filter(|asset| seen.insert(asset.id.clone()))
        .cloned()
        .collect::<Vec<_>>();
    let total = candidates.len();
    (candidates.into_iter().take(max_images).collect(), total)
}

fn analysis_status(
    requested: usize,
    completed: u32,
    partial: u32,
    errors: &[String],
) -> &'static str {
    if requested == 0 {
        "nothing_to_analyze"
    } else if errors.is_empty() && completed as usize == requested {
        "completed"
    } else if completed + partial == 0 {
        "failed"
    } else {
        "partial"
    }
}

fn refresh_status(scan_errors: &[String], stage_errors: &[&[String]]) -> &'static str {
    if !scan_errors.is_empty() {
        "degraded"
    } else if stage_errors.iter().any(|errors| !errors.is_empty()) {
        "partial"
    } else {
        "completed"
    }
}

/// SHA-256 and byte length of a file, read in fixed-size blocks. Media files
/// run to gigabytes; reading one whole to hash it held the entire file in
/// memory (measured: 547 MB peak resident for a 529 MB file).
fn hash_file_streaming(path: &std::path::Path) -> std::io::Result<(String, u64)> {
    use sha2::Digest;
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut block = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        total += read as u64;
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

/// `gallery_list_assets` page size bounds.
const MAX_ASSET_PAGE: usize = 500;
/// `gallery_timeline` bounds for both the period count and images per period.
const MAX_TIMELINE_PERIODS: usize = 500;
use crate::types::{
    ANALYZE_MODES, ANNOTATION_KINDS, CAPTION_STYLES, FACE_STATUSES, GALLERY_MODES,
    IMPORT_MEDIA_TYPES, SEARCH_MODES, TIMELINE_PERIODS,
};

/// The one refusal for a value outside a closed vocabulary: the same list
/// the tool's input schema enumerates, so the two cannot drift apart.
pub(crate) fn require_one_of(
    field: &str,
    value: &str,
    allowed: &[&str],
) -> Result<(), McpToolError> {
    if allowed.contains(&value) {
        return Ok(());
    }
    Err(McpToolError::invalid_argument(format!(
        "unknown {field} '{value}' — {field} is one of {}",
        allowed.join(", ")
    )))
}

/// The timeline bucket for an EXIF `DateTimeOriginal` (`YYYY:MM:DD hh:mm:ss`),
/// or `undated`. The date is validated before it is sliced: an absent or
/// malformed date used to be cut like a date, so a year bucket was named
/// `unkn`, a month bucket `unknown`, and a decade `unk0s`.
fn timeline_period_key(period: &str, date_taken: Option<&str>) -> String {
    const UNDATED: &str = "undated";
    let Some(date) = date_taken else {
        return UNDATED.to_string();
    };
    let bytes = date.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range)
            .is_some_and(|part| part.iter().all(u8::is_ascii_digit))
    };
    if !(digits(0..4) && digits(5..7) && matches!(bytes.get(4), Some(b':' | b'-'))) {
        return UNDATED.to_string();
    }
    match period {
        "month" => format!("{}-{}", &date[0..4], &date[5..7]),
        "decade" => format!("{}0s", &date[0..3]),
        _ => date[0..4].to_string(),
    }
}

/// Score gallery images by Levenshtein tag similarity: for each (term, tag)
/// pair at or above `min_similarity`, accumulate max(sim × confidence) per
/// image, then rank descending. Shared by the collage's search-terms and
/// similar-to-index modes — previously two inline copies of this loop (with
/// gallery_search's detail-collecting variant a third).
pub(crate) fn rank_images_by_tag_similarity(
    all_tags: &[(crate::gallery::TagRecord, String)],
    terms: &[String],
    min_similarity: f64,
    exclude_relative_path: Option<&str>,
) -> Vec<(String, f64)> {
    let mut image_scores: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for (tag, relative_path) in all_tags {
        if exclude_relative_path == Some(relative_path.as_str()) {
            continue;
        }
        for term in terms {
            let sim = levenshtein_similarity(term, &tag.value);
            if sim >= min_similarity {
                let weighted = sim * tag.confidence;
                let entry = image_scores.entry(relative_path.clone()).or_insert(0.0);
                *entry = (*entry).max(weighted);
            }
        }
    }
    let mut ranked: Vec<(String, f64)> = image_scores.into_iter().collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    ranked
}

/// One media-block display hint per ranked path that resolves to a gallery
/// asset — the shared display surface of the tags and semantic search
/// cores. The caller projects its ranked tuples down to paths (the tuple
/// shapes differ); the asset lookup and media-block shape are shared.
fn ranked_image_display_hints<'a>(
    assets: &[crate::gallery::ImageRecord],
    paths: impl Iterator<Item = &'a String>,
) -> Vec<String> {
    paths
        .filter_map(|path| {
            let image = assets.iter().find(|image| image.relative_path == *path)?;
            Some(crate::media_block::media_block_with_gallery_asset_id(
                "image",
                &image.absolute_path,
                None,
                None,
                Some(&image.id),
            ))
        })
        .collect()
}

#[tool_router(router = gallery_router, vis = "pub")]
impl MediaServer {
    // Supplied metadata lives in the index even in read-only gallery mode.
    // Host invocation authorization is the boundary: `user` classifies supplied
    // metadata, not proof of human identity/approval. Source bytes stay untouched.
    #[tool(
        description = "Create a manually supplied researcher tag or note on a stable gallery_asset_id. Does not modify source media. Identical model suggestions remain separate. Provenance classifies supplied metadata, not authenticated human identity; authorization is the existing host boundary."
    )]
    pub async fn gallery_annotation_create(
        &self,
        Parameters(request): Parameters<GalleryAnnotationCreateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_annotation_create", async {
            validate_annotation_value(&request.value)?;
            require_one_of("kind", &request.kind, &ANNOTATION_KINDS)?;
            self.gallery_store.get_by_id(&request.gallery_asset_id).map_err(map_gallery_store_error)?;
            let annotation = self.gallery_store.tag_image(&request.gallery_asset_id, &request.kind, &request.value, 1.0, "user")
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({"annotation": annotation, "provenance": "researcher_supplied", "gallery_changed": true}))
        }).await
    }

    #[tool(
        description = "List researcher-authored tags and notes for a stable gallery_asset_id, excluding model suggestions. Missing source files do not hide retained annotations."
    )]
    pub async fn gallery_annotation_list(
        &self,
        Parameters(request): Parameters<GalleryAnnotationListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_annotation_list", async {
            self.gallery_store
                .get_by_id(&request.gallery_asset_id)
                .map_err(map_gallery_store_error)?;
            let annotations = self
                .gallery_store
                .get_tags(&request.gallery_asset_id)
                .map_err(map_gallery_store_error)?
                .into_iter()
                .filter(|tag| {
                    tag.model_used == "user" && matches!(tag.tag_type.as_str(), "tag" | "note")
                })
                .map(|tag| hkask_media::wire::GalleryAnnotationWireRow {
                    id: tag.id,
                    image_id: Some(tag.image_id),
                    tag_type: tag.tag_type,
                    value: tag.value,
                    confidence: Some(tag.confidence),
                    model_used: Some(tag.model_used),
                    created_at: tag.created_at,
                })
                .collect::<Vec<_>>();
            let response = hkask_media::wire::GalleryAnnotationListResponse {
                gallery_asset_id: Some(request.gallery_asset_id),
                annotations,
                provenance: Some("researcher_supplied".to_string()),
            };
            serde_json::to_value(response).map_err(|error| {
                McpToolError::internal(format!("serialize gallery_annotation_list: {error}"))
            })
        })
        .await
    }

    #[tool(
        description = "Update only a researcher-authored tag or note by stable asset and annotation IDs. Preserves annotation identity and creation provenance."
    )]
    pub async fn gallery_annotation_update(
        &self,
        Parameters(request): Parameters<GalleryAnnotationUpdateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_annotation_update", async {
            validate_annotation_value(&request.value)?;
            self.gallery_store.update_user_annotation(&request.gallery_asset_id, &request.annotation_id, &request.value).map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({"gallery_asset_id": request.gallery_asset_id, "annotation_id": request.annotation_id, "value": request.value, "provenance": "researcher_supplied", "gallery_changed": true}))
        }).await
    }

    #[tool(
        description = "Delete only the named researcher annotation, never model tags, other user annotations, or source bytes."
    )]
    pub async fn gallery_annotation_delete(
        &self,
        Parameters(request): Parameters<GalleryAnnotationDeleteRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_annotation_delete", async {
            self.gallery_store.delete_user_annotation(&request.gallery_asset_id, &request.annotation_id).map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({"gallery_asset_id": request.gallery_asset_id, "annotation_id": request.annotation_id, "deleted": true, "gallery_changed": true}))
        }).await
    }

    // ── Gallery tools ────────────────────────────────────────────────────────

    #[tool(
        description = "Organize a photo gallery. Point at a folder — the system creates the index, scans for images, and returns status. Use gallery_search to find photos by content."
    )]
    pub async fn gallery_organize(
        &self,
        Parameters(GalleryOrganizeRequest {
            path,
            mode,
            recursive,
            auto_analyze,
        }): Parameters<GalleryOrganizeRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_organize", async {
            require_one_of("mode", &mode, &GALLERY_MODES)?;
            let gallery_mode: GalleryMode = mode.parse().map_err(map_gallery_store_error)?;

            let raw_path = PathBuf::from(&path);
            hkask_mcp_server::ensure_existing_dir(&raw_path, "Gallery path")?;
            let canonical_path = crate::admit_local_media_read(&path)?;
            if gallery_mode == GalleryMode::Destructive {
                crate::admit_local_media_destructive_write(&canonical_path.to_string_lossy())?;
            }
            let mut state = GalleryState::new(raw_path, gallery_mode.clone());
            state.validate().map_err(map_media_error)?;
            let record = self
                .gallery_store
                .open(&state.path.to_string_lossy(), gallery_mode)
                .map_err(map_gallery_store_error)?;
            state.mode = record.mode.parse().map_err(map_gallery_store_error)?;
            state.gallery_id = Some(record.id.clone());
            let scan = state.scan(recursive, None);
            let reconciled = self
                .gallery_store
                .reconcile(&record.id, &scan)
                .map_err(map_gallery_store_error)?;
            // Activation follows successful persistence. Failed validation/scan persistence
            // cannot replace the previously active gallery.
            *self
                .gallery_state
                .lock()
                .map_err(|error| map_media_error(MediaError::Io(error.to_string())))? = Some(state);
            let mut result = serde_json::json!({
                "status": if scan.errors.is_empty() { "organized" } else { "degraded" },
                "gallery_id": record.id, "root_path": record.root_path,
                "mode": record.mode, "requested_mode": mode,
                "mode_preserved": record.mode != mode,
                "images_added": reconciled.added, "images_changed": reconciled.changed,
                "images_restored": reconciled.restored, "images_missing": reconciled.missing,
                "unchanged": reconciled.unchanged, "total_images": reconciled.total,
                "scan_complete": scan.errors.is_empty(), "scan_errors": scan.errors,
                "gallery_changed": true,
            });
            if auto_analyze && !reconciled.analysis_assets.is_empty() {
                let _admission = self.admit_heavy_operation()?;
                let pipelines = DEFAULT_ANALYSIS_PIPELINES.map(String::from);
                let analysis = self
                    .run_analysis_on_assets_detailed(&reconciled.analysis_assets, &pipelines)
                    .await;
                result["auto_analyzed"] = serde_json::json!(analysis.completed);
                result["auto_analyzed_partial"] = serde_json::json!(analysis.partial);
                result["analyze_errors"] = serde_json::json!(analysis.errors);
            }
            Ok(result)
        })
        .await
    }

    #[tool(description = "Get gallery status: path, mode, image count, and total size.")]
    pub async fn gallery_status(
        &self,
        Parameters(NoArguments {}): Parameters<NoArguments>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_status", async {
            match self.access_gallery() {
                Ok(ga) => Ok(serde_json::json!({
                    "gallery_id": ga.gallery_id,
                    "image_count": ga.image_count,
                    "total_size_bytes": ga.total_size_bytes,
                    "mode": ga.mode,
                    "root_path": ga.root_path.display().to_string(),
                })),
                Err(e) => Ok(serde_json::json!({
                    "status": "no_gallery",
                    "message": e.to_string(),
                })),
            }
        })
        .await
    }

    #[tool(
        description = "Search your gallery. Mode 'tags' (default) fuzzy-matches researcher tags/notes and model suggestions, returning per-match provenance; works without embeddings. Mode 'semantic' matches visual descriptions by caption-embedding cosine similarity (requires gallery_analyze captions); pass image_index in semantic mode for similar images. Caption embeddings are stored per image and reused across searches; the response reports cached and stored counts."
    )]
    pub async fn gallery_search(
        &self,
        Parameters(GallerySearchRequest {
            query,
            mode,
            image_index,
            limit,
            tag_types,
            min_similarity,
        }): Parameters<GallerySearchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_search", async {
            let mode = mode.as_deref().unwrap_or("tags");
            require_one_of("mode", mode, &SEARCH_MODES)?;
            if mode == "tags" && query.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "query must not be empty in tags mode",
                ));
            }
            if mode == "semantic" && query.trim().is_empty() && image_index.is_none() {
                return Err(McpToolError::invalid_argument(
                    "semantic mode requires a query or an image_index",
                ));
            }
            // Arguments that could only produce an empty answer, or that the
            // selected mode would ignore, are refused: an empty result must
            // mean nothing matched.
            if let Some(limit) = limit {
                validate_item_count("limit", limit, 1, MAX_SEARCH_RESULTS)?;
            }
            if let Some(min_similarity) = min_similarity
                && !(0.0..=1.0).contains(&min_similarity)
            {
                return Err(McpToolError::invalid_argument(format!(
                    "min_similarity must be between 0.0 and 1.0, got {min_similarity}"
                )));
            }
            if let Some(unknown) = tag_types
                .iter()
                .flatten()
                .find(|tag_type| !TAG_TYPES.contains(&tag_type.to_lowercase().as_str()))
            {
                return Err(McpToolError::invalid_argument(format!(
                    "unknown tag type '{unknown}' — tag_types filters by {}",
                    TAG_TYPES.join(", ")
                )));
            }
            if mode == "tags" && image_index.is_some() {
                return Err(McpToolError::invalid_argument(
                    "image_index finds similar images in semantic mode; tags mode searches by query only",
                ));
            }
            if mode == "semantic" && tag_types.is_some() {
                return Err(McpToolError::invalid_argument(
                    "tag_types filters tags mode; semantic mode compares scene descriptions only",
                ));
            }

            match mode {
                "semantic" => {
                    let _admission = self.admit_heavy_operation()?;
                    self.gallery_search_semantic(query, image_index, limit, min_similarity)
                        .await
                }
                _ => {
                    self.gallery_search_tags(query, limit, tag_types, min_similarity)
                }
            }
        })
        .await
    }

    /// Tags-mode core: fuzzy match against user and model metadata (the original
    /// gallery_search body).
    fn gallery_search_tags(
        &self,
        query: String,
        limit: Option<usize>,
        tag_types: Option<Vec<String>>,
        min_similarity: Option<f64>,
    ) -> Result<serde_json::Value, McpToolError> {
        let ga = self.access_gallery().map_err(map_media_error)?;

        let all_tags = self
            .gallery_store
            .get_all_tags(&ga.gallery_id)
            .map_err(map_gallery_store_error)?;

        let limit = limit.unwrap_or(TAG_SEARCH_DEFAULT_LIMIT);
        let min_sim = min_similarity.unwrap_or(DEFAULT_MIN_SIMILARITY);
        let type_filter: Option<Vec<String>> =
            tag_types.map(|t| t.into_iter().map(|s| s.to_lowercase()).collect());

        let mut image_scores: std::collections::HashMap<String, (f64, Vec<serde_json::Value>)> =
            std::collections::HashMap::new();

        for (tag, relative_path) in &all_tags {
            if let Some(ref filter) = type_filter
                && !filter.contains(&tag.tag_type.to_lowercase())
            {
                continue;
            }

            let sim = levenshtein_similarity(&query, &tag.value);
            if sim < min_sim {
                continue;
            }

            let weighted_sim = sim * tag.confidence;
            let entry = image_scores
                .entry(relative_path.clone())
                .or_insert((0.0, Vec::new()));
            entry.0 = entry.0.max(weighted_sim);
            entry.1.push(serde_json::json!({
                "tag_type": tag.tag_type,
                "value": tag.value,
                "similarity": sim,
                "confidence": tag.confidence,
                "annotation_id": tag.id,
                "provenance": if tag.model_used == "user" { "researcher_supplied" } else { "model" },
                "model_used": tag.model_used,
            }));
        }

        let mut ranked: Vec<(String, f64, Vec<serde_json::Value>)> = image_scores
            .into_iter()
            .map(|(path, (score, matches))| (path, score, matches))
            .collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        ranked.truncate(limit);

        let assets = self
            .gallery_store
            .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
            .map_err(map_gallery_store_error)?;
        let display_hints: Vec<String> =
            ranked_image_display_hints(&assets, ranked.iter().map(|(path, _, _)| path));

        let results: Vec<serde_json::Value> = ranked.into_iter().filter_map(|(path, score, matches)| {
            let image = assets.iter().find(|image| image.relative_path == path)?;
            Some(serde_json::json!({ "image": path, "image_id": image.id, "metadata_stale": image.metadata_stale,
                "score": score, "matching_tags": matches }))
        }).collect();

        Ok(serde_json::json!({
            "query": query,
            "mode": "tags",
            "results": results,
            "total_matches": results.len(),
            "display_hints": display_hints,
        }))
    }

    /// Semantic-mode core (the former gallery_find_similar body): caption-
    /// embedding cosine similarity against the query text or a reference
    /// image's caption.
    async fn gallery_search_semantic(
        &self,
        query: String,
        image_index: Option<usize>,
        limit: Option<usize>,
        min_similarity: Option<f64>,
    ) -> Result<serde_json::Value, McpToolError> {
        let limit = limit.unwrap_or(SEMANTIC_SEARCH_DEFAULT_LIMIT);
        let min_similarity = min_similarity.unwrap_or(DEFAULT_MIN_SIMILARITY) as f32;
        let query_label = if query.trim().is_empty() {
            format!("image_index={}", image_index.unwrap_or(0))
        } else {
            query.clone()
        };

        // Determine the query embedding
        let query_embedding: Vec<f32> = if !query.trim().is_empty() {
            self.embed_text(&query).await?
        } else if let Some(idx) = image_index {
            let image_id = self.resolve_image_id(idx).map_err(map_media_error)?;
            let tags = self
                .gallery_store
                .get_tags(&image_id)
                .map_err(|e| map_media_error(e.into()))?;
            let captions: Vec<&str> = tags
                .iter()
                .filter(|t| t.tag_type == "caption")
                .map(|t| t.value.as_str())
                .collect();
            if captions.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "Image has no caption. Run gallery_analyze first to generate scene descriptions.",
                ));
            }
            let caption_text = captions.join(" ");
            self.embed_text(&caption_text).await?
        } else {
            // Unreachable: the tool's input validation requires a query or
            // an image_index in semantic mode.
            return Err(McpToolError::invalid_argument(
                "semantic mode requires a query or an image_index",
            ));
        };

        // Collect captions for all images in the gallery
        let ga = self.access_gallery().map_err(map_media_error)?;

        let all_tags = self
            .gallery_store
            .get_all_tags(&ga.gallery_id)
            .map_err(|e| map_media_error(e.into()))?;

        let candidates = group_caption_candidates(&all_tags);

        if candidates.is_empty() {
            return Ok(serde_json::json!({
                "query": query_label,
                "mode": "semantic",
                "results": [],
                "message": "No captions found. Run gallery_analyze first.",
            }));
        }

        let assets = self
            .gallery_store
            .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
            .map_err(map_gallery_store_error)?;

        // Embed candidate captions once and store them: the first semantic
        // search over a gallery pays one paid embedding call per captioned
        // image, later searches serve each caption from the store (MD-C5).
        // An embedding failure still drops that candidate from the ranking —
        // the dropped count is surfaced so it is never read as "no similar
        // images".
        let (candidate_embeddings, cached_embeddings, stored_embeddings, failed_embeddings) = self
            .embed_caption_candidates(
                &candidates,
                &assets,
                hkask_inference::model_constants::embedding_model().as_deref(),
                &BridgeCaptionEmbedder,
            )
            .await?;

        // Compute cosine similarity and rank
        let mut scored: Vec<(String, f32)> = candidates
            .iter()
            .zip(candidate_embeddings.iter())
            .filter_map(|((path, _), emb)| {
                if emb.is_empty() {
                    return None;
                }
                let sim = hkask_types::similarity::cosine_similarity(&query_embedding, emb) as f32;
                if sim >= min_similarity {
                    Some((path.clone(), sim))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);

        let display_hints: Vec<String> =
            ranked_image_display_hints(&assets, scored.iter().map(|(path, _)| path));

        let results: Vec<serde_json::Value> = scored.into_iter().filter_map(|(path, score)| {
            let image = assets.iter().find(|image| image.relative_path == path)?;
            Some(serde_json::json!({"image": path, "image_id": image.id, "metadata_stale": image.metadata_stale, "similarity": score}))
        }).collect();

        Ok(serde_json::json!({
            "query": query_label,
            "mode": "semantic",
            "results": results,
            "failed_embeddings": failed_embeddings,
            "caption_embeddings_cached": cached_embeddings,
            "caption_embeddings_stored": stored_embeddings,
            "display_hints": display_hints,
        }))
    }

    /// The cache key for a stored caption embedding: the sha256 of the
    /// exact caption text, so a re-analyzed caption re-embeds instead of
    /// ranking against the vector of an earlier caption.
    fn caption_sha256(caption: &str) -> String {
        use sha2::Digest;
        format!("{:x}", sha2::Sha256::digest(caption.as_bytes()))
    }

    /// Embed the candidate captions, serving each from the stored caption
    /// embedding when it was stored from this exact caption text under this
    /// exact model, and storing each fresh embedding as it is made (MD-C5:
    /// the first semantic search over a gallery pays one paid embedding call
    /// per captioned image; later searches serve the captions from the
    /// store). Returns the vectors aligned with `candidates` plus the
    /// (cached, stored, failed) counts — an embedding failure still drops
    /// that candidate from the ranking, counted and surfaced. The embedder
    /// seam keeps the cache pinnable without the bridge: production passes
    /// `BridgeCaptionEmbedder`, the pin a counter.
    async fn embed_caption_candidates(
        &self,
        candidates: &[(String, String)],
        assets: &[crate::gallery::ImageRecord],
        model: Option<&str>,
        embedder: &dyn CaptionEmbedder,
    ) -> Result<(Vec<Vec<f32>>, u32, u32, u32), McpToolError> {
        let mut vectors = Vec::with_capacity(candidates.len());
        let mut cached = 0u32;
        let mut stored = 0u32;
        let mut failed = 0u32;
        for (path, caption) in candidates {
            let image_id = assets
                .iter()
                .find(|image| &image.relative_path == path)
                .map(|image| image.id.clone());
            let caption_sha = Self::caption_sha256(caption);
            let mut from_cache = false;
            if let (Some(image_id), Some(model)) = (&image_id, model) {
                if let Some((stored_sha, stored_model, vector)) = self
                    .gallery_store
                    .get_caption_embedding(image_id)
                    .map_err(map_gallery_store_error)?
                    && stored_sha == caption_sha
                    && stored_model == model
                {
                    vectors.push(vector);
                    cached += 1;
                    from_cache = true;
                }
            }
            if from_cache {
                continue;
            }
            match embedder.embed(self, caption).await {
                Ok(vector) => {
                    if let (Some(image_id), Some(model)) = (&image_id, model) {
                        // A cache write failure must not drop the answer: the
                        // ranking uses the fresh embedding either way.
                        let _ = self.gallery_store.put_caption_embedding(
                            image_id,
                            &caption_sha,
                            model,
                            &vector,
                        );
                    }
                    stored += 1;
                    vectors.push(vector);
                }
                Err(_) => {
                    failed += 1;
                    vectors.push(vec![]);
                }
            }
        }
        Ok((vectors, cached, stored, failed))
    }

    #[tool(
        description = "Refresh the gallery: scan for new/removed images, then update all AI metadata (objects, colors, composition, scene descriptions). Face detection is OFF by default. When include_faces=true, also scans the face reference folder (mcp/media/faces/ by default) for new reference faces, then auto-matches detected faces against the face_registry — named faces get person names instead of face_group numbers."
    )]
    pub async fn gallery_refresh(
        &self,
        Parameters(GalleryRefreshRequest {
            recursive,
            include_faces,
            max_images,
        }): Parameters<GalleryRefreshRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_refresh", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            let (scan, reconciled) = self
                .rescan_gallery(&ga, recursive)
                .map_err(map_media_error)?;
            let gid = &ga.gallery_id;
            let added = reconciled.added;
            let total = reconciled.total;
            let persisted = scan.entries.len();

            let mut pipeline_names = vec!["objects", "colors", "composition", "scene"];
            if include_faces {
                pipeline_names.push("faces");
            }
            let pipelines: Vec<String> =
                pipeline_names.into_iter().map(|s| s.to_string()).collect();

            // An unchanged gallery can still hold stale metadata (organize's
            // auto_analyze=false, a prior max_images truncation, or a
            // provider failure), so the selection is the active stale set
            // plus this scan's changes — not this scan's changes alone.
            let active_assets = self
                .gallery_store
                .list_assets(gid, 0, i64::MAX as usize)
                .map_err(map_gallery_store_error)?;
            let (analysis_assets, analysis_candidates) =
                refresh_analysis_selection(&reconciled, &active_assets, max_images);
            let analysis_requested = analysis_assets.len();
            let _admission = if analysis_requested > 0 || include_faces {
                Some(self.admit_heavy_operation()?)
            } else {
                None
            };
            let analysis = self
                .run_analysis_on_assets_detailed(&analysis_assets, &pipelines)
                .await;

            let mut faces_matched = 0u32;
            let mut registry_count = 0usize;
            let mut match_errors: Vec<String> = Vec::new();
            let mut face_scan_errors: Vec<String> = Vec::new();
            let mut face_scan = serde_json::json!(null);
            if include_faces {
                // Stage 1: scan the face reference folder for new reference
                // faces. Default folder: mcp/media/faces/. Skipped silently if
                // the folder does not exist.
                let folder = crate::default_face_folder();
                if folder.is_dir() {
                    match self.run_face_scan_folder(&folder, false).await {
                        Ok(result) => {
                            face_scan = result;
                        }
                        Err(e) => {
                            face_scan_errors.push(format!("face_scan_folder: {}", e));
                        }
                    }
                }

                // Stage 2: match detected faces against the registry.
                let registry = match self.gallery_store.list_faces(Some("valid")) {
                    Ok(faces) => faces,
                    Err(e) => {
                        match_errors.push(format!("Failed to query face registry: {}", e));
                        Vec::new()
                    }
                };
                registry_count = registry.len();

                if !registry.is_empty() {
                    let (matched, errs) = self.run_face_matching(&ga, &registry).await;
                    faces_matched = matched;
                    match_errors.extend(errs);
                }
            }

            let status = refresh_status(
                &scan.errors,
                &[&analysis.errors, &face_scan_errors, &match_errors],
            );

            Ok(serde_json::json!({
                "status": status,
                "gallery_id": gid,
                "gallery_changed": true,
                "scan": {
                    "images_added": added,
                    "images_changed": reconciled.changed,
                    "images_missing": reconciled.missing,
                    "images_restored": reconciled.restored,
                    "complete": scan.errors.is_empty(),
                    "errors": scan.errors,
                    "total_images": total,
                    "persisted": persisted,
                },
                "analysis": {
                    "status": analysis_status(
                        analysis_requested,
                        analysis.completed,
                        analysis.partial,
                        &analysis.errors,
                    ),
                    "images_requested": analysis_requested,
                    "images_analyzed": analysis.durable_progress(),
                    "images_completed": analysis.completed,
                    "images_partial": analysis.partial,
                    "images_pending_after_bound": analysis_candidates.saturating_sub(analysis_requested),
                    "pipelines": pipelines,
                },
                "face_scan_folder": face_scan,
                "face_matching": {
                    "faces_matched": faces_matched,
                    "registry_entries": registry_count,
                },
                "errors": {
                    "analysis": analysis.errors,
                    "face_scan": face_scan_errors,
                    "matching": match_errors,
                },
            }))
        })
        .await
    }

    // ── Image tools ──────────────────────────────────────────────────────────

    #[tool(
        description = "Describe an image in detail. Choose a style: descriptive (full scene), artistic (poetic), technical (photographic analysis), or alt_text (accessibility)."
    )]
    pub async fn describe_image(
        &self,
        Parameters(DescribeImageRequest { image_url, style }): Parameters<DescribeImageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "describe_image", async {
            // An unknown style rendered an empty instruction block: the
            // model was sent a prompt with no task and billed for it.
            // Checked before admission and before any DNS lookup.
            let style_str = style.as_deref().unwrap_or("descriptive");
            require_one_of("style", style_str, &CAPTION_STYLES)?;
            let _admission = self.admit_heavy_operation()?;
            // Local files must lie within allowed read roots (SEC-01); network
            // URLs pass DNS-validated SSRF checks. Inline data: URIs are
            // decoded by load_image_as_png_base64 directly — they are not
            // HTTP(S) URLs and must not reach the URL validator.
            if !image_url.starts_with("data:") {
                if crate::is_local_media_path(&image_url) {
                    crate::admit_local_media_read(&image_url)?;
                } else {
                    validate_tool_url_with_dns(&image_url).await?;
                }
            }
            let mut vars = HashMap::new();
            vars.insert("style", style_str);
            let prompt = self
                .render_prompt("caption", &vars)
                .map_err(|e| McpToolError::internal(format!("Template render failed: {}", e)))?;

            let (vision_model, _vision_label) = self.require_vision()?;
            let params = hkask_types::template::LLMParameters::default();
            let image_b64 = crate::gallery::vision::load_image_as_png_base64(&image_url)
                .await
                .map_err(crate::error::map_media_error)?;
            let r = self
                .vision_port
                .generate_vision(&prompt, &[image_b64], &params, Some(vision_model.as_str()))
                .await
                .map_err(|e| classify_inference_error("Vision inference failed", e))?;

            Ok(serde_json::json!({"description": r.text.trim(), "style": style_str}))
        })
        .await
    }

    // ── Analysis tools ──────────────────────────────────────────────────────

    #[tool(
        description = "Analyze gallery images with AI: objects, colors, composition, and scene descriptions by default. Faces require explicit pipelines=[\"faces\"] (alone or with other pipelines). User annotations are preserved; model suggestions remain distinct."
    )]
    pub async fn gallery_analyze(
        &self,
        Parameters(GalleryAnalyzeRequest {
            mode,
            image_indices,
            pipelines,
            max_images,
        }): Parameters<GalleryAnalyzeRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_analyze", async {
            let pipelines = validate_analysis_pipelines(pipelines)?;
            let ga = self.access_gallery().map_err(map_media_error)?;
            let target = validate_analysis_target(
                &mode,
                image_indices,
                ga.image_count as usize,
                max_images,
            )?;

            let indices = match target {
                AnalysisTarget::Indices(indices) => indices,
                AnalysisTarget::New => {
                    let assets = self
                        .gallery_store
                        .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
                        .map_err(map_gallery_store_error)?;
                    let mut pending = Vec::new();
                    for (index, image) in assets.iter().enumerate() {
                        let needs_analysis = if image.metadata_stale {
                            true
                        } else {
                            self.gallery_store
                                .get_tags(&image.id)
                                .map_err(map_gallery_store_error)?
                                .is_empty()
                        };
                        if needs_analysis {
                            pending.push(index);
                            if pending.len() == max_images {
                                break;
                            }
                        }
                    }
                    pending
                }
            };

            if indices.is_empty() {
                return Ok(serde_json::json!({
                    "status": "nothing_to_analyze",
                    "message": "No images to analyze.",
                    "pipelines_run": pipelines,
                }));
            }

            let _admission = self.admit_heavy_operation()?;
            let analysis = self
                .run_analysis_on_indices_detailed(&ga, &indices, &pipelines)
                .await;

            let vision_label = self
                .resolve_vision_model()
                .map(|(_, label)| label)
                .unwrap_or_else(|| "none".to_string());

            let status = analysis_status(
                indices.len(),
                analysis.completed,
                analysis.partial,
                &analysis.errors,
            );
            Ok(serde_json::json!({
                "status": status,
                "images_analyzed": analysis.durable_progress(),
                "images_completed": analysis.completed,
                "images_partial": analysis.partial,
                "total_images": indices.len(),
                "pipelines_run": pipelines,
                "model": vision_label,
                "errors": analysis.errors,
            }))
        })
        .await
    }

    #[tool(
        description = "Name a face group from gallery_analyze using a registered face_id from the face registry (auto-resolves to 'First Last'). After naming, gallery_search can find photos of that person by name."
    )]
    pub async fn gallery_name_face(
        &self,
        Parameters(GalleryNameFaceRequest {
            face_group,
            image_index,
            image_id,
            face_tag_id,
            rename,
            face_id,
        }): Parameters<GalleryNameFaceRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_name_face", async {
            // MD-C7: require a registered face_id from face_registry so face
            // naming is anchored to a registry identity rather than bare text.
            let fid = face_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    McpToolError::invalid_argument(
                        "face_id from the face registry is required to name faces; register the person first with face_register",
                    )
                })?;
            let resolved_name = self
                .gallery_store
                .get_face(fid)
                .map(|face| format!("{} {}", face.first_name, face.last_name))
                .map_err(|e| {
                    McpToolError::not_found(format!("Face registry ID not found: {e}"))
                })?;

            let ga = self.access_gallery().map_err(map_media_error)?;
            let all_tags = self
                .gallery_store
                .get_all_tags(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;

            // face_index is image-local (the model's array position), not a
            // gallery-wide person group. Resolve exactly one image's face
            // tag — by stable tag id, or by image identity plus face_index —
            // and refuse the old gallery-wide group interpretation.
            let mut targets = Vec::new();
            if let Some(tag_id) = face_tag_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let Some((tag, _)) = all_tags
                    .iter()
                    .find(|(tag, _)| tag.id == tag_id && tag.tag_type == "face")
                else {
                    return Err(McpToolError::not_found(format!(
                        "face tag {tag_id} not found in the current gallery"
                    )));
                };
                if let Some(face_group) = face_group
                    && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&tag.value)
                    && let Some(index) = parsed["face_index"].as_u64()
                    && index != face_group as u64
                {
                    return Err(McpToolError::invalid_argument(format!(
                        "face_group {face_group} does not match face tag {tag_id} (face_index {index})"
                    )));
                }
                targets.push(tag);
            } else {
                let Some(face_group) = face_group else {
                    return Err(McpToolError::invalid_argument(
                        "face_group is required with image_index or image_id; omit it only when face_tag_id names the exact face tag",
                    ));
                };
                let image = if let Some(image_id) = image_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.gallery_store
                        .get_by_id(image_id)
                        .map_err(|e| {
                            McpToolError::not_found(format!(
                                "Image not found for face naming: {e}"
                            ))
                        })?
                } else if let Some(index) = image_index {
                    self.gallery_store
                        .get_image(&ga.gallery_id, Some(index), None)
                        .map_err(|e| {
                            McpToolError::not_found(format!(
                                "Image not found at index {index}: {e}"
                            ))
                        })?
                } else {
                    return Err(McpToolError::invalid_argument(
                        "gallery-wide face_group naming is not supported: face_index is image-local, not a person cluster. Provide image_index or image_id with face_group, or face_tag_id.",
                    ));
                };
                if image.gallery_id != ga.gallery_id || image.missing {
                    return Err(McpToolError::not_found(format!(
                        "image {} is not an active asset of the current gallery",
                        image.id
                    )));
                }
                let mut image_face_tags = 0u32;
                for (tag, _) in &all_tags {
                    if tag.image_id != image.id || tag.tag_type != "face" {
                        continue;
                    }
                    image_face_tags += 1;
                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&tag.value)
                        && parsed["face_index"].as_u64() == Some(face_group as u64)
                    {
                        targets.push(tag);
                    }
                }
                if targets.is_empty() {
                    return Err(McpToolError::not_found(format!(
                        "no detected face carries face_group {face_group} in image {} ({image_face_tags} face tags present); run gallery_analyze with pipelines=[\"faces\"] to detect faces",
                        image.id
                    )));
                }
            }

            let mut renamed = 0u32;
            let mut skipped_already_named = 0u32;
            for tag in targets {
                let parsed = serde_json::from_str::<serde_json::Value>(&tag.value)
                    .unwrap_or(serde_json::Value::Null);
                let already_named = parsed
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| !name.trim().is_empty())
                    || parsed
                        .get("face_id")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|face_id| !face_id.trim().is_empty());
                if already_named && !rename {
                    skipped_already_named += 1;
                    continue;
                }
                let mut new_value = serde_json::json!({
                    "face_index": parsed["face_index"]
                        .as_u64()
                        .or(face_group.map(|group| group as u64))
                        .unwrap_or_default(),
                    "face_id": fid,
                    "name": resolved_name,
                });
                if let Some(bbox) = parsed.get("bbox").cloned() {
                    new_value["bbox"] = bbox;
                }
                self.gallery_store
                    .replace_tag(
                        &tag.id,
                        &tag.image_id,
                        "face",
                        &new_value.to_string(),
                        1.0,
                        "user",
                    )
                    .map_err(map_gallery_store_error)?;
                renamed += 1;
            }

            if renamed == 0 && skipped_already_named > 0 {
                return Ok(serde_json::json!({
                    "status": "already_named",
                    "face_group": face_group,
                    "name": resolved_name,
                    "images_updated": 0,
                    "skipped_already_named": skipped_already_named,
                }));
            }
            Ok(serde_json::json!({
                "status": "named",
                "face_group": face_group,
                "name": resolved_name,
                "images_updated": renamed,
                "skipped_already_named": skipped_already_named,
            }))
        })
        .await
    }

    // ── Face registry tools ─────────────────────────────────────────────────

    #[tool(
        description = "Validate a gallery image as a face reference for facial recognition. Checks: exactly 1 face, face coverage ≥15%, frontal pose, good lighting, no occlusion, sharp focus. Returns structured pass/fail with specific reasons."
    )]
    pub async fn face_validate(
        &self,
        Parameters(FaceValidateRequest { image_index }): Parameters<FaceValidateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_validate", async {
            let _admission = self.admit_heavy_operation()?;
            let image_url = self
                .resolve_image_url(image_index)
                .map_err(map_media_error)?;

            let (vision_model, _vision_label) = self.require_vision()?;

            let validation = vision::validate_face_reference(
                &self.vision_port,
                &self.template_env,
                &image_url,
                Some(vision_model.as_str()),
            )
            .await
            .map_err(map_media_error)?;

            Ok(serde_json::json!(validation))
        })
        .await
    }

    #[tool(
        description = "Register a face reference with a person's name. Validates the image with the vision model against 6 criteria (face count, coverage, pose, lighting, occlusion, clarity); force=true skips validation and registers directly as valid. Stores in the face_registry table for matching during gallery_refresh with include_faces=true."
    )]
    pub async fn face_register(
        &self,
        Parameters(FaceRegisterRequest {
            image_index,
            first_name,
            last_name,
            force,
        }): Parameters<FaceRegisterRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_register", async {
            if first_name.trim().is_empty() || last_name.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "first_name and last_name must not be blank",
                ));
            }
            let _admission = if force {
                None
            } else {
                Some(self.admit_heavy_operation()?)
            };
            let (image_id, image_url) = self
                .resolve_image_id_and_url(image_index)
                .map_err(map_media_error)?;

            let (record, validation) = self
                .register_face_from_url(&image_id, &image_url, &first_name, &last_name, "", force)
                .await?;

            Ok(serde_json::json!({
                "face_id": record.id,
                "first_name": record.first_name,
                "last_name": record.last_name,
                "status": record.status,
                "validation": validation,
                "notes": record.notes,
            }))
        })
        .await
    }

    #[tool(
        description = "Scan a folder of reference face images (with YAML sidecars) and register each in face_registry. Default: mcp/media/faces/"
    )]
    pub async fn face_scan_folder(
        &self,
        Parameters(FaceScanFolderRequest { folder_path, force }): Parameters<FaceScanFolderRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_scan_folder", async {
            let _admission = if force {
                None
            } else {
                Some(self.admit_heavy_operation()?)
            };
            let folder = if let Some(p) = folder_path {
                std::path::PathBuf::from(p)
            } else {
                crate::default_face_folder()
            };

            hkask_mcp_server::ensure_existing_dir(&folder, "Face folder")?;
            let folder = folder.canonicalize().map_err(|e| {
                hkask_mcp_server::server::map_io_error(
                    e,
                    &format!("Cannot resolve face folder '{}'", folder.display()),
                )
            })?;

            self.run_face_scan_folder(&folder, force).await
        })
        .await
    }

    #[tool(
        description = "List all registered faces in the face registry. Optionally filter by status: 'valid' or 'rejected' (any other value is refused)."
    )]
    pub async fn face_list(
        &self,
        Parameters(FaceListRequest { status }): Parameters<FaceListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_list", async {
            if let Some(status) = status.as_deref() {
                require_one_of("status", status, &FACE_STATUSES)?;
            }
            let faces = self
                .gallery_store
                .list_faces(status.as_deref())
                .map_err(|e| map_media_error(e.into()))?;

            Ok(serde_json::json!({
                "count": faces.len(),
                "faces": faces,
            }))
        })
        .await
    }

    #[tool(
        description = "Remove a face from the registry by its ID (returned by face_register or face_list)."
    )]
    pub async fn face_remove(
        &self,
        Parameters(FaceRemoveRequest { face_id }): Parameters<FaceRemoveRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "face_remove", async {
            self.gallery_store
                .remove_face(&face_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "status": "removed",
                "face_id": face_id,
            }))
        })
        .await
    }

    #[tool(
        description = "Group the current gallery's images by the EXIF capture date: year, month (YYYY-MM) or decade, newest period first. Images without a readable capture date are grouped under 'undated'. count and per_period are 1 to 500."
    )]
    pub async fn gallery_timeline(
        &self,
        Parameters(GalleryTimelineRequest {
            period,
            count,
            per_period,
            search_terms,
        }): Parameters<GalleryTimelineRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_timeline", async {
            require_one_of("period", &period, &TIMELINE_PERIODS)?;
            validate_item_count("count", count, 1, MAX_TIMELINE_PERIODS)?;
            validate_item_count("per_period", per_period, 1, MAX_TIMELINE_PERIODS)?;
            let ga = self.access_gallery().map_err(map_media_error)?;

            // Asset identity travels with every timeline result so inline and
            // panel renderers resolve the same shared media player.
            let mut dated_images: Vec<(String, String, String, String)> = Vec::new();
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
                .map_err(map_gallery_store_error)?;
            for img in assets {
                if let Some(ref terms) = search_terms {
                    // A store failure must not silently drop images from the
                    // timeline — propagate so the operator sees the DB error.
                    let tags = self
                        .gallery_store
                        .get_tags(&img.id)
                        .map_err(|e| map_media_error(e.into()))?;
                    let matches = terms.iter().any(|term| {
                        tags.iter()
                            .any(|t| t.value.to_lowercase().contains(&term.to_lowercase()))
                    });
                    if !matches {
                        continue;
                    }
                }

                let exif = Self::extract_exif(&img.absolute_path);
                let period_key =
                    timeline_period_key(&period, exif.get("date_taken").and_then(|v| v.as_str()));

                dated_images.push((period_key, img.relative_path, img.absolute_path, img.id));
            }

            let mut periods: std::collections::BTreeMap<String, Vec<(String, String, String)>> =
                std::collections::BTreeMap::new();
            for (key, rel, abs, asset_id) in &dated_images {
                periods.entry(key.clone()).or_default().push((
                    rel.clone(),
                    abs.clone(),
                    asset_id.clone(),
                ));
            }

            let mut result_periods: Vec<serde_json::Value> = Vec::new();
            let mut display_hints: Vec<String> = Vec::new();
            for (key, images) in periods.iter().rev().take(count) {
                let selected: Vec<&(String, String, String)> =
                    images.iter().take(per_period).collect();
                result_periods.push(serde_json::json!({
                    "period": key,
                    "total_images": images.len(),
                    "images": selected.iter().map(|(rel, _, _)| rel.clone()).collect::<Vec<_>>(),
                }));
                // One renderable ```media block per selected image so the agent
                // can surface them inline; the D18 MediaWidget resolves the
                // filesystem path via PathMediaStorage.
                for (_, absolute_path, asset_id) in &selected {
                    display_hints.push(crate::media_block::media_block_with_gallery_asset_id(
                        "image",
                        absolute_path,
                        None,
                        None,
                        Some(asset_id),
                    ));
                }
            }

            Ok(serde_json::json!({
                "period_type": period,
                "periods": result_periods,
                "display_hints": display_hints,
            }))
        })
        .await
    }

    // Historical generation evidence remains readable.

    #[tool(
        description = "Read historical or source-derived lineage for a gallery asset, including any saved historical workflow graph. Read-only evidence inspection never replays a retired operation. Returns lineage: null if none is recorded."
    )]
    pub async fn gallery_lineage(
        &self,
        Parameters(GalleryLineageRequest { image_index }): Parameters<GalleryLineageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_lineage", async {
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            let lineage = self
                .gallery_store
                .get_generation(&image_id)
                .map_err(|e| map_media_error(e.into()))?;
            let historical_workflow = lineage
                .as_ref()
                .and_then(|record| record.workflow_id.as_deref())
                .map(|id| self.gallery_store.get_workflow(id))
                .transpose()
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "image_index": image_index,
                "lineage": lineage,
                "historical_workflow": historical_workflow,
            }))
        })
        .await
    }

    /// List gallery assets in index order — the library/panel data source.
    #[tool(
        description = "List gallery assets in index order (0-based — index `offset + i` in the result is the image_index other gallery tools accept), paginated. Returns each asset's index, path, media type, and dimensions. Requires gallery_organize first."
    )]
    pub async fn gallery_list_assets(
        &self,
        Parameters(GalleryListAssetsRequest { offset, limit }): Parameters<
            GalleryListAssetsRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_assets", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            validate_item_count("limit", limit, 1, MAX_ASSET_PAGE)?;
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, offset, limit)
                .map_err(map_gallery_store_error)?;
            let total = self
                .gallery_store
                .count_assets(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;
            let records: Vec<GalleryAssetWireRow> = assets
                .iter()
                .enumerate()
                .map(|(i, image)| GalleryAssetWireRow {
                    index: offset + i,
                    id: Some(image.id.clone()),
                    missing: image.missing,
                    metadata_stale: image.metadata_stale,
                    path: image.absolute_path.clone(),
                    media_type: image.media_type.clone(),
                    width: image.width,
                    height: image.height,
                    format: image.format.clone(),
                    added_at: image.added_at.clone(),
                })
                .collect();
            serde_json::to_value(GalleryListAssetsResponse {
                gallery_id: ga.gallery_id,
                total,
                offset,
                limit,
                assets: records,
            })
            .map_err(|error| {
                McpToolError::internal(format!(
                    "gallery_list_assets response serialization failed: {error}"
                ))
            })
        })
        .await
    }

    /// Get complete details for a gallery asset in a single call — the image
    /// record (path, dimensions, format, media_type), all user/model tags,
    /// generation lineage (if recorded), and face registry entries. This is
    /// the inspector-panel data source.
    #[tool(
        description = "Get complete details for a gallery asset — record, tags, lineage, OMC creation graph, transcript-render origin, and face associations in a single call. The inspector-panel data source."
    )]
    pub async fn gallery_asset_detail(
        &self,
        Parameters(GalleryAssetDetailRequest {
            image_index,
            image_id,
        }): Parameters<GalleryAssetDetailRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_asset_detail", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            let image = match (image_index, image_id) {
                (Some(index), None) => {
                    self.gallery_store
                        .get_image(&ga.gallery_id, Some(index), None)
                }
                (None, Some(id)) => self.gallery_store.get_by_id(&id),
                _ => {
                    return Err(McpToolError::invalid_argument(
                        "Supply exactly one of image_index or image_id",
                    ));
                }
            }
            .map_err(map_gallery_store_error)?;
            let tags = self
                .gallery_store
                .get_tags(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            let lineage = self
                .gallery_store
                .get_generation(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            let omc_creation_graph =
                self.gallery_store
                    .get_omc_creation_graph(&image.id)
                    .map_err(|e| map_media_error(e.into()))?
                    .map(|record| {
                        serde_json::from_str::<crate::omc::CreationGraph>(&record.graph_json)
                            .map_err(|error| {
                                McpToolError::internal(format!(
                                    "stored OMC creation graph for {} is invalid: {error}",
                                    image.id
                                ))
                            })
                    })
                    .transpose()?;
            let transcript_render =
                crate::transcript_store::get_render(&**self.gallery_store.driver(), &image.id)
                    .map_err(crate::tools::educt::map_store_error)?;
            let faces = self
                .gallery_store
                .get_faces_for_image(&image.id)
                .map_err(|e| map_media_error(e.into()))?;
            Ok(serde_json::json!({
                "image": &image,
                "tags": &tags,
                "lineage": &lineage,
                "omc_creation_graph": &omc_creation_graph,
                "transcript_render": &transcript_render,
                "faces": &faces,
            }))
        })
        .await
    }

    #[tool(
        description = "Delete an Asset from the gallery index. Linked transcripts are preserved and explicitly detached. By default the source file remains usable by those transcripts. delete_file=true requires destructive gallery mode and removes the source before deleting the gallery identity; a later index failure reports that the source was already deleted. Supply exactly one of image_index or image_id."
    )]
    pub async fn gallery_delete_image(
        &self,
        Parameters(GalleryDeleteImageRequest {
            image_index,
            image_id,
            delete_file,
        }): Parameters<GalleryDeleteImageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_delete_image", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            // Resolution mirrors gallery_asset_detail: exactly one of the
            // positional index (active gallery) or the stable id.
            let image = match (image_index, image_id) {
                (Some(index), None) => self
                    .gallery_store
                    .get_image(&ga.gallery_id, Some(index), None)
                    .map_err(|e| map_gallery_store_error(e))?,
                (None, Some(id)) => self
                    .gallery_store
                    .get_by_id(&id)
                    .map_err(|e| map_gallery_store_error(e))?,
                _ => {
                    return Err(McpToolError::invalid_argument(
                        "Supply exactly one of image_index or image_id",
                    ));
                }
            };
            let driver = &**self.gallery_store.driver();
            let transcripts_detached =
                crate::transcript_store::count_linked_transcripts(driver, &image.id)
                    .map_err(crate::tools::educt::map_store_error)?;
            if delete_file {
                // The permission is the mode of the gallery that owns the
                // asset. An id resolves across galleries, so the active
                // gallery's mode says nothing about this file.
                let owner = self
                    .gallery_store
                    .get(&image.gallery_id)
                    .map_err(map_gallery_store_error)?;
                if owner.mode != GalleryMode::Destructive.as_str() {
                    return Err(McpToolError::permission_denied(format!(
                        "Deleting an original file requires destructive gallery mode; the gallery at {} is {}. Use delete_file=false to remove only the index entry",
                        owner.root_path, owner.mode
                    )));
                }
                crate::admit_local_media_destructive_write(&image.absolute_path)?;
                let path = std::path::Path::new(&image.absolute_path);
                std::fs::remove_file(path).map_err(|error| {
                    map_media_error(MediaError::AssetPersistence(format!(
                        "delete source file {}: {error}",
                        path.display()
                    )))
                })?;
            }
            self.gallery_store
                .delete_image(&image.id)
                .map_err(|error| {
                    if delete_file {
                        map_media_error(MediaError::AssetPersistence(format!(
                            "source file was deleted, but gallery index deletion failed for {}: {error}; reconcile the index before retrying",
                            image.id
                        )))
                    } else {
                        map_media_error(error.into())
                    }
                })?;
            serde_json::to_value(hkask_media::wire::GalleryDeleteImageResponse {
                deleted: true,
                image_id: image.id,
                file_deleted: delete_file,
                transcripts_detached,
                gallery_changed: true,
            })
            .map_err(|error| {
                McpToolError::internal(format!(
                    "serialize gallery_delete_image response: {error}"
                ))
            })
        })
        .await
    }

    /// Import a video or audio file into the gallery index. Computes SHA-256
    /// hash for deduplication and indexes the file for gallery search (the
    /// former gallery_add_video / gallery_add_audio pair, merged).
    #[tool(
        description = "Import a video or audio file into the gallery whose folder contains it (not necessarily the active gallery); the file must be inside an organized gallery folder. Records its SHA-256 and indexes it. media_type is 'video' or 'audio' and must match the file's streams when ffprobe is available; video width/height are read from the file unless supplied."
    )]
    pub async fn gallery_add_media(
        &self,
        Parameters(GalleryAddMediaRequest {
            path,
            media_type,
            width,
            height,
        }): Parameters<GalleryAddMediaRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_add_media", async {
            // ffprobe is a heavy subprocess; it shares the same four-slot
            // authority as the other direct heavy RPCs.
            let _admission = self.admit_heavy_operation()?;
            let media_type = media_type.to_lowercase();
            require_one_of("media_type", &media_type, &IMPORT_MEDIA_TYPES)?;
            let (kind, fallback_ext) = if media_type == "video" {
                ("video", "mp4")
            } else {
                ("audio", "mp3")
            };
            hkask_mcp_server::ensure_existing_file(&path, "media file")?;
            let file_path = std::path::Path::new(&path)
                .canonicalize()
                .map_err(|error| McpToolError::invalid_argument(format!("{path}: {error}")))?;
            // The asset belongs to the gallery whose folder contains it, not
            // whichever gallery is active.
            let gallery = self
                .gallery_store
                .containing(&file_path)
                .map_err(|e| map_media_error(e.into()))?
                .ok_or_else(|| {
                    McpToolError::failed_precondition(format!(
                        "{path} is not inside any gallery folder; run gallery_organize on its folder first"
                    ))
                })?;
            // The declared kind is checked against the file's streams when
            // ffprobe is available: a wav recorded as video would render as
            // a video asset everywhere its kind is read.
            let probed = if self.ffmpeg.available {
                Some(
                    self.ffmpeg
                        .probe(&file_path.to_string_lossy())
                        .await
                        .map_err(|error| {
                            McpToolError::invalid_argument(format!(
                                "{path} is not readable as media: {error}"
                            ))
                        })?,
                )
            } else {
                None
            };
            if let Some(probe) = &probed {
                let actual = if probe.has_video_stream { "video" } else { "audio" };
                if actual != kind {
                    return Err(McpToolError::invalid_argument(format!(
                        "{path} is {actual}, not {kind}; pass media_type '{actual}'"
                    )));
                }
            }
            let (hash, size_bytes) = hash_file_streaming(&file_path).map_err(|error| {
                hkask_mcp_server::server::map_io_error(error, &format!("read {kind} file {path}"))
            })?;
            let ext = file_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or(fallback_ext)
                .to_string();
            let record = self
                .gallery_store
                .add_media(
                    &gallery.id,
                    &file_path.to_string_lossy(),
                    &hash,
                    width.or(probed.as_ref().map(|probe| probe.width)).unwrap_or(0),
                    height.or(probed.as_ref().map(|probe| probe.height)).unwrap_or(0),
                    &ext,
                    size_bytes,
                    kind,
                )
                .map_err(|e| map_media_error(e.into()))?;
            let mut value = serde_json::to_value(&record)
                .map_err(|e| McpToolError::internal(format!("encode {kind} record: {e}")))?;
            // Render the imported media inline in the media widget —
            // without a display_hint the caller has no way to view it.
            if let Some(object) = value.as_object_mut() {
                object.insert("gallery_changed".into(), serde_json::Value::Bool(true));
                object.insert(
                    "display_hint".into(),
                    serde_json::Value::String(
                        crate::media_block::media_block_with_gallery_asset_id(
                            kind,
                            &record.absolute_path,
                            crate::omc::tool_to_omc("gallery_add_media"),
                            Some(&crate::media_block::provenance_for_tool(
                                "gallery_add_media",
                                serde_json::json!({"path": path, "media_type": kind}),
                                None,
                            )),
                            Some(&record.id),
                        ),
                    ),
                );
            }
            Ok(value)
        })
        .await
    }

    /// Create a new album in the current gallery. Albums are metadata-only
    /// groupings — assets stay in place on disk. An asset can be in
    /// multiple albums.
    #[tool(
        description = "Create a new album in the current gallery, optionally nested under one of its albums (parent_id). Albums are metadata-only groupings — assets stay in place on disk. An asset can be in multiple albums."
    )]
    pub async fn gallery_create_album(
        &self,
        Parameters(GalleryCreateAlbumRequest { name, parent_id }): Parameters<
            GalleryCreateAlbumRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_create_album", async {
            if name.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "album name must not be empty",
                ));
            }
            let ga = self.access_gallery().map_err(map_media_error)?;
            let record = self
                .gallery_store
                .create_album(&ga.gallery_id, &name, parent_id.as_deref())
                .map_err(map_gallery_store_error)?;
            serde_json::to_value(&record)
                .map_err(|e| McpToolError::internal(format!("encode album record: {e}")))
        })
        .await
    }

    /// List all albums in the current gallery.
    #[tool(description = "List all albums in the current gallery.")]
    pub async fn gallery_list_albums(
        &self,
        Parameters(NoArguments {}): Parameters<NoArguments>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_albums", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            let albums = self
                .gallery_store
                .list_albums(&ga.gallery_id)
                .map_err(|e| map_media_error(e.into()))?;
            serde_json::to_value(&albums)
                .map_err(|e| McpToolError::internal(format!("encode album list: {e}")))
        })
        .await
    }

    /// Add a gallery asset to an album.
    #[tool(
        description = "Add an asset of the current gallery to one of its albums. Idempotent — re-adding is a no-op. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_move_to_album(
        &self,
        Parameters(GalleryMoveToAlbumRequest {
            image_index,
            album_id,
        }): Parameters<GalleryMoveToAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_move_to_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            self.gallery_store
                .add_to_album(&album_id, &image_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "added": true,
                "album_id": album_id,
                "image_index": image_index,
            }))
        })
        .await
    }

    /// Remove a gallery asset from an album.
    #[tool(
        description = "Remove an asset of the current gallery from one of its albums. Idempotent — removing a non-member is a no-op. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_remove_from_album(
        &self,
        Parameters(GalleryRemoveFromAlbumRequest {
            image_index,
            album_id,
        }): Parameters<GalleryRemoveFromAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_remove_from_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_id = self
                .resolve_image_id(image_index)
                .map_err(map_media_error)?;
            self.gallery_store
                .remove_from_album(&album_id, &image_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "removed": true,
                "album_id": album_id,
                "image_index": image_index,
            }))
        })
        .await
    }

    /// Delete an album. Assets remain in the gallery — only the album
    /// grouping and its memberships are removed.
    #[tool(
        description = "Delete an album of the current gallery, with its nested albums. Assets remain in the gallery — only the album groupings and their memberships are removed."
    )]
    pub async fn gallery_delete_album(
        &self,
        Parameters(GalleryDeleteAlbumRequest { album_id }): Parameters<GalleryDeleteAlbumRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_delete_album", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            self.gallery_store
                .delete_album(&album_id)
                .map_err(map_gallery_store_error)?;
            Ok(serde_json::json!({
                "deleted": true,
                "album_id": album_id,
            }))
        })
        .await
    }

    /// List all image indices in an album.
    #[tool(
        description = "List the assets in an album of the current gallery as stable ids and current indices. An album id that is not an album of the current gallery is not_found."
    )]
    pub async fn gallery_list_album_members(
        &self,
        Parameters(GalleryListAlbumMembersRequest { album_id }): Parameters<
            GalleryListAlbumMembersRequest,
        >,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "gallery_list_album_members", async {
            let ga = self.access_gallery().map_err(map_media_error)?;
            self.gallery_store
                .album_in(&ga.gallery_id, &album_id)
                .map_err(map_gallery_store_error)?;
            let image_ids = self
                .gallery_store
                .list_album_members(&album_id)
                .map_err(map_gallery_store_error)?;
            let assets = self
                .gallery_store
                .list_assets(&ga.gallery_id, 0, i64::MAX as usize)
                .map_err(map_gallery_store_error)?;
            let image_indices: Vec<usize> = assets
                .iter()
                .enumerate()
                .filter_map(|(index, image)| image_ids.contains(&image.id).then_some(index))
                .collect();
            let image_ids: Vec<&str> = image_indices
                .iter()
                .map(|index| assets[*index].id.as_str())
                .collect();
            Ok(serde_json::json!({
                "album_id": album_id,
                "image_ids": image_ids,
                "image_indices": image_indices,
                "count": image_indices.len(),
            }))
        })
        .await
    }
}

/// The boxed future shape of a caption embed — one shared lifetime, so the
/// production embedder can borrow the server and the caption together.
type CaptionEmbedFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<Vec<f32>, McpToolError>> + Send + 'a>,
>;

/// How the semantic search embeds a caption — the seam that keeps the
/// embedding cache pinnable without the inference bridge: production goes
/// through `embed_text`, the pin carries a counter.
pub(crate) trait CaptionEmbedder: Sync {
    fn embed<'a>(&'a self, server: &'a MediaServer, caption: &'a str) -> CaptionEmbedFuture<'a>;
}

/// The production embedder: the inference bridge through `embed_text`.
struct BridgeCaptionEmbedder;

impl CaptionEmbedder for BridgeCaptionEmbedder {
    fn embed<'a>(&'a self, server: &'a MediaServer, caption: &'a str) -> CaptionEmbedFuture<'a> {
        Box::pin(async move { server.embed_text(caption).await })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    struct ResearchInference;
    crate::test_support::media_inference_stub!(ResearchInference,
        generate(self, _prompt): { Box::pin(async { panic!("research CRUD/search must not call inference") }) }
    );

    pub(crate) fn research_server() -> MediaServer {
        let store =
            GalleryStore::from_driver(SqliteDriver::in_memory_driver()).expect("gallery store");
        MediaServer::new(
            hkask_types::WebID::new(),
            Arc::new(ResearchInference),
            Arc::new(Mutex::new(None)),
            Arc::new(store),
            templates::create_env().expect("templates"),
            FfmpegRunner::detect(),
            YtDlpRunner::detect(),
            jobs::new_job_store(),
            None,
            Default::default(),
        )
    }

    struct DescribeVision;
    crate::test_support::media_inference_stub!(DescribeVision,
        generate(self, _prompt): {
            Box::pin(async { panic!("describe_image must not call text generate") })
        },
        generate_vision(self, _prompt, _images): {
            Box::pin(async {
                Ok(hkask_types::InferenceResult {
                    text: "a tiny image".to_string(),
                    model: "test-vision".into(),
                    usage: Default::default(),
                    finish_reason: "stop".into(),
                    tool_calls: vec![],
                    reasoning: None,
                })
            })
        }
    );

    struct VisionEnvGuard(Option<String>);
    impl Drop for VisionEnvGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => unsafe { std::env::set_var(crate::models::VISION_ENV, value) },
                None => unsafe { std::env::remove_var(crate::models::VISION_ENV) },
            }
        }
    }

    pub(crate) fn payload(response: &str) -> serde_json::Value {
        let response = serde_json::from_str(response).expect("tool response JSON");
        hkask_types::tool_response::unwrap_tool_envelope(response)
    }

    #[test]
    fn semantic_candidates_group_captions_by_image_id_not_adjacency() {
        let tag = |image_id: &str, value: &str| {
            (
                crate::gallery::TagRecord {
                    id: format!("{image_id}-{value}"),
                    image_id: image_id.to_string(),
                    tag_type: "caption".to_string(),
                    value: value.to_string(),
                    confidence: 1.0,
                    model_used: "test".to_string(),
                    created_at: "now".to_string(),
                },
                format!("{image_id}.jpg"),
            )
        };
        let tags = vec![
            tag("a", "user caption"),
            tag("b", "other"),
            tag("a", "model caption"),
        ];
        let candidates = group_caption_candidates(&tags);
        assert_eq!(candidates.len(), 2);
        assert_eq!(
            candidates[0],
            (
                "a.jpg".to_string(),
                "user caption model caption".to_string()
            )
        );
        assert_eq!(candidates[1], ("b.jpg".to_string(), "other".to_string()));
    }

    /// MD-C5: the first semantic pass over a caption embeds it once and
    /// stores the vector; the second serves it from the store. A changed
    /// caption or a changed model re-embeds.
    #[tokio::test]
    async fn semantic_caption_embeddings_are_stored_and_reused_across_searches()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingCaptionEmbedder {
            calls: AtomicUsize,
        }
        impl CaptionEmbedder for CountingCaptionEmbedder {
            fn embed<'a>(
                &'a self,
                _server: &'a MediaServer,
                _caption: &'a str,
            ) -> CaptionEmbedFuture<'a> {
                Box::pin(async move {
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![0.1, 0.2, 0.3])
                })
            }
        }

        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        image::RgbImage::new(2, 2).save(dir.path().join("one.png"))?;
        server
            .gallery_organize(crate::test_support::read_only_organize_request(dir.path()))
            .await?;
        let ga = server.access_gallery()?;
        let image = server
            .gallery_store
            .list_assets(&ga.gallery_id, 0, 1)?
            .remove(0);
        server.gallery_store.tag_image(
            &image.id,
            "caption",
            "a red square",
            0.9,
            "vision-model",
        )?;
        let assets = server.gallery_store.list_assets(&ga.gallery_id, 0, 10)?;
        let candidates = vec![(image.relative_path.clone(), "a red square".to_string())];
        let embedder = CountingCaptionEmbedder {
            calls: AtomicUsize::new(0),
        };

        let (_, cached, stored, failed) = server
            .embed_caption_candidates(&candidates, &assets, Some("m"), &embedder)
            .await?;
        assert_eq!((cached, stored, failed), (0, 1, 0), "the first pass stores");
        let (_, cached, stored, failed) = server
            .embed_caption_candidates(&candidates, &assets, Some("m"), &embedder)
            .await?;
        assert_eq!(
            (cached, stored, failed),
            (1, 0, 0),
            "the second pass serves the caption from the store"
        );
        assert_eq!(
            embedder.calls.load(Ordering::SeqCst),
            1,
            "the caption was embedded exactly once"
        );

        let changed = vec![(image.relative_path.clone(), "a blue circle".to_string())];
        let (_, cached, stored, failed) = server
            .embed_caption_candidates(&changed, &assets, Some("m"), &embedder)
            .await?;
        assert_eq!(
            (cached, stored, failed),
            (0, 1, 0),
            "a changed caption re-embeds (the stored hash no longer matches)"
        );
        let (_, cached, stored, failed) = server
            .embed_caption_candidates(&changed, &assets, Some("other"), &embedder)
            .await?;
        assert_eq!(
            (cached, stored, failed),
            (0, 1, 0),
            "a changed model re-embeds (vectors from different models are not comparable)"
        );
        Ok(())
    }

    /// expect: Retired workflow graphs remain inspectable evidence, not executable operations.
    #[tokio::test]
    async fn historical_workflow_is_readable_through_lineage()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        image::RgbImage::new(2, 2).save(dir.path().join("historical.png"))?;
        server
            .gallery_organize(crate::test_support::read_only_organize_request(dir.path()))
            .await?;
        let ga = server.access_gallery()?;
        let image = server
            .gallery_store
            .list_assets(&ga.gallery_id, 0, 1)?
            .remove(0);
        let no_lineage = payload(
            &server
                .gallery_lineage(Parameters(GalleryLineageRequest { image_index: 0 }))
                .await?,
        );
        assert!(no_lineage["lineage"].is_null());
        assert!(no_lineage["historical_workflow"].is_null());
        let graph = r#"{"steps":[{"id":"historical-step","tool":"retired-operation"}]}"#;
        let workflow = server.gallery_store.record_workflow(graph)?;
        server.gallery_store.record_generation(
            &image.id,
            "historical-operation",
            None,
            None,
            None,
            None,
            None,
            Some(&workflow.id),
            None,
        )?;
        let result = payload(
            &server
                .gallery_lineage(Parameters(GalleryLineageRequest { image_index: 0 }))
                .await?,
        );
        assert_eq!(result["historical_workflow"]["graph_json"], graph);
        assert_eq!(result["historical_workflow"]["id"], workflow.id);
        assert_eq!(result["lineage"]["op"], "historical-operation");
        Ok(())
    }

    /// expect: Researcher annotations survive actual scans and successful reanalysis,
    /// remain searchable/readable by stable IDs, and never alter source bytes. [P1]
    #[tokio::test]
    async fn researcher_annotations_roundtrip_scan_analysis_search_and_owned_delete()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        let path = dir.path().join("specimen.png");
        image::RgbImage::new(2, 2).save(&path)?;
        let original = std::fs::read(&path)?;
        server
            .gallery_organize(crate::test_support::read_only_organize_request(dir.path()))
            .await?;
        let ga = server.access_gallery()?;
        let image = server
            .gallery_store
            .list_assets(&ga.gallery_id, 0, 10)?
            .remove(0);
        let model =
            server
                .gallery_store
                .tag_image(&image.id, "tag", "specimen", 0.8, "vision-model")?;
        let create = |kind: &str, value: &str| {
            Parameters(GalleryAnnotationCreateRequest {
                gallery_asset_id: image.id.clone(),
                kind: kind.into(),
                value: value.into(),
            })
        };
        let tag = payload(
            &server
                .gallery_annotation_create(create("tag", "specimen"))
                .await?,
        );
        let note = payload(
            &server
                .gallery_annotation_create(create("note", "Inspect fracture"))
                .await?,
        );
        let tag_id = tag["annotation"]["id"].as_str().ok_or("tag id")?;
        let note_id = note["annotation"]["id"].as_str().ok_or("note id")?;
        assert_ne!(tag_id, model.id);
        let repeated = payload(
            &server
                .gallery_annotation_create(create("tag", "specimen"))
                .await?,
        );
        assert_eq!(repeated["annotation"], tag["annotation"]);
        server
            .gallery_organize(crate::test_support::read_only_organize_request(dir.path()))
            .await?;
        assert_eq!(server.gallery_store.get_by_id(&image.id)?.id, image.id);
        // Exercise the production persistence seam after a successful analysis;
        // provider transport is independent from metadata ownership semantics.
        assert!(server.gallery_store.persist_analysis_for_tag_types(
            &image,
            &[("tag".into(), "specimen".into(), 0.9)],
            &["tag".into()],
            "vision-model",
            true
        )?);
        let listed = payload(
            &server
                .gallery_annotation_list(Parameters(GalleryAnnotationListRequest {
                    gallery_asset_id: image.id.clone(),
                }))
                .await?,
        );
        assert_eq!(
            listed["annotations"].as_array().ok_or("annotations")?.len(),
            2
        );
        let found = payload(
            &server
                .gallery_search(Parameters(GallerySearchRequest {
                    query: "specimen".into(),
                    mode: Some("tags".into()),
                    image_index: None,
                    limit: Some(10),
                    tag_types: Some(vec!["tag".into()]),
                    min_similarity: Some(1.0),
                }))
                .await?,
        );
        assert_eq!(found["results"][0]["image_id"], image.id);
        let matches = found["results"][0]["matching_tags"]
            .as_array()
            .ok_or("matching tags")?;
        assert!(
            matches
                .iter()
                .any(|matched| matched["annotation_id"] == tag_id
                    && matched["provenance"] == "researcher_supplied")
        );
        assert!(
            matches
                .iter()
                .any(|matched| matched["provenance"] == "model")
        );
        server
            .gallery_annotation_update(Parameters(GalleryAnnotationUpdateRequest {
                gallery_asset_id: image.id.clone(),
                annotation_id: note_id.into(),
                value: "Recheck fracture".into(),
            }))
            .await?;
        let updated = server.gallery_store.get_tags(&image.id)?;
        assert!(
            updated
                .iter()
                .any(|tag| tag.id == note_id && tag.value == "Recheck fracture")
        );
        assert!(
            server
                .gallery_annotation_delete(Parameters(GalleryAnnotationDeleteRequest {
                    gallery_asset_id: image.id.clone(),
                    annotation_id: updated
                        .iter()
                        .find(|tag| tag.model_used == "vision-model")
                        .ok_or("retained model suggestion")?
                        .id
                        .clone(),
                }))
                .await
                .is_err()
        );
        server
            .gallery_annotation_delete(Parameters(GalleryAnnotationDeleteRequest {
                gallery_asset_id: image.id.clone(),
                annotation_id: tag_id.into(),
            }))
            .await?;
        let remaining = server.gallery_store.get_tags(&image.id)?;
        assert!(remaining.iter().any(|tag| tag.id == note_id));
        assert!(remaining.iter().any(|tag| tag.model_used == "vision-model"));
        assert!(!remaining.iter().any(|tag| tag.id == tag_id));
        assert_eq!(std::fs::read(&path)?, original);

        assert!(
            server
                .gallery_annotation_list(Parameters(GalleryAnnotationListRequest {
                    gallery_asset_id: "absent".into()
                }))
                .await
                .is_err()
        );
        Ok(())
    }

    /// expect: No implicit analysis path requests faces; explicit consent still works. [P1]
    #[test]
    fn researcher_analysis_defaults_omit_faces() {
        assert!(
            !validate_analysis_pipelines(None)
                .expect("defaults")
                .iter()
                .any(|pipeline| pipeline == "faces")
        );
        assert_eq!(
            validate_analysis_pipelines(Some(vec!["faces".into()])).expect("explicit faces"),
            vec!["faces"]
        );
        assert!(!DEFAULT_ANALYSIS_PIPELINES.contains(&"faces"));
    }

    /// expect: Selection validation preserves caller order, removes duplicates, and never truncates requested indices. [P1]
    #[test]
    fn selection_validation_is_ordered_deduplicated_and_bounded() {
        let target = validate_analysis_target("selection", Some(vec![3, 1, 3]), 4, 3);
        assert_eq!(target.ok(), Some(AnalysisTarget::Indices(vec![3, 1])));
        assert!(validate_analysis_target("selection", Some(vec![1, 1, 2]), 4, 2).is_err());
    }

    /// expect: Invalid gallery analysis requests fail before any inference work can begin. [P1]
    #[test]
    fn analysis_request_validation_rejects_invalid_modes_bounds_and_indices() {
        assert!(validate_analysis_target("recent", None, 3, 1).is_err());
        assert!(validate_analysis_target("all", None, 3, 0).is_err());
        assert!(validate_analysis_target("selection", None, 3, 3).is_err());
        assert!(validate_analysis_target("selection", Some(vec![3]), 3, 3).is_err());
        assert!(validate_analysis_target("new", Some(vec![0]), 3, 3).is_err());
    }

    /// expect: Pipeline selection rejects empty and unknown names instead of silently doing no work. [P1]
    #[test]
    fn analysis_pipeline_validation_is_strict() {
        assert!(validate_analysis_pipelines(Some(Vec::new())).is_err());
        assert!(validate_analysis_pipelines(Some(vec![String::new()])).is_err());
        assert!(validate_analysis_pipelines(Some(vec!["depth".into()])).is_err());
        assert_eq!(
            validate_analysis_pipelines(Some(vec!["scene".into(), "objects".into()])).ok(),
            Some(vec!["scene".into(), "objects".into()])
        );
    }

    /// expect: Lifecycle status distinguishes complete, partial, failed, degraded, and empty work. [P1]
    #[test]
    fn analysis_and_refresh_statuses_reflect_progress_and_errors() {
        let errors = vec!["failure".to_string()];
        assert_eq!(analysis_status(0, 0, 0, &[]), "nothing_to_analyze");
        assert_eq!(analysis_status(2, 2, 0, &[]), "completed");
        assert_eq!(analysis_status(2, 1, 0, &errors), "partial");
        assert_eq!(analysis_status(2, 0, 1, &errors), "partial");
        assert_eq!(analysis_status(2, 0, 0, &errors), "failed");
        assert_eq!(refresh_status(&errors, &[&[]]), "degraded");
        assert_eq!(refresh_status(&[], &[&errors]), "partial");
        assert_eq!(refresh_status(&[], &[&[]]), "completed");
    }

    use crate::test_support::{live_input_schema, wire};

    /// Organize `dir` (holding `count` generated 2x2 images) as the active
    /// gallery in `mode`; returns the gallery id.
    async fn organize(
        server: &MediaServer,
        dir: &std::path::Path,
        count: usize,
        mode: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        for index in 0..count {
            image::RgbImage::from_pixel(2, 2, image::Rgb([index as u8 * 40, 0, 0]))
                .save(dir.join(format!("zz-{index}.png")))?;
        }
        let organized = payload(
            &server
                .gallery_organize(wire(serde_json::json!({"path": dir, "mode": mode}))?)
                .await?,
        );
        Ok(organized["gallery_id"]
            .as_str()
            .ok_or("gallery id")?
            .to_string())
    }

    /// The listing response is the shared wire contract: exact key set and
    /// typed round-trip.
    #[tokio::test]
    async fn gallery_list_assets_matches_the_shared_wire_contract()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 2, "read-only").await?;
        let response = payload(
            &server
                .gallery_list_assets(wire(serde_json::json!({}))?)
                .await?,
        );
        let typed: hkask_media::wire::GalleryListAssetsResponse =
            serde_json::from_value(response.clone())?;
        assert!(!typed.gallery_id.is_empty());
        assert_eq!(typed.total, 2);
        assert_eq!(typed.offset, 0);
        assert_eq!(typed.limit, 100);
        assert_eq!(typed.assets.len(), 2);
        for (position, asset) in typed.assets.iter().enumerate() {
            assert_eq!(asset.index, position);
            assert!(asset.id.as_deref().is_some_and(|id| !id.is_empty()));
            assert!(!asset.path.is_empty());
            assert_eq!(asset.media_type, "image");
            assert_eq!((asset.width, asset.height), (2, 2));
            assert!(!asset.format.is_empty());
            assert!(!asset.added_at.is_empty());
            assert!(!asset.missing);
        }
        let mut keys: Vec<&str> = response["assets"][0]
            .as_object()
            .expect("asset object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        let mut expected = vec![
            "index",
            "id",
            "missing",
            "metadata_stale",
            "path",
            "media_type",
            "width",
            "height",
            "format",
            "added_at",
        ];
        expected.sort_unstable();
        assert_eq!(keys, expected);
        Ok(())
    }

    /// dcterms:identifier: `MediaServer::gallery_delete_image`
    /// expect: A file in a gallery I organized read-only is never deleted,
    /// whichever gallery happens to be active.
    /// pre: gallery A read-only with one image; gallery B destructive and active.
    /// post: delete_file on A's asset by id is permission_denied naming A's mode;
    /// the file and the index row remain. The same request on B's own asset deletes.
    #[tokio::test]
    async fn deleting_a_file_needs_the_owning_gallery_to_be_destructive()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let read_only = crate::test_support::contained_tempdir()?;
        let destructive = crate::test_support::contained_tempdir()?;
        organize(&server, read_only.path(), 1, "read-only").await?;
        let kept = payload(
            &server
                .gallery_list_assets(wire(serde_json::json!({}))?)
                .await?,
        );
        let kept_id = kept["assets"][0]["id"]
            .as_str()
            .ok_or("asset id")?
            .to_string();
        let kept_path = std::path::PathBuf::from(kept["assets"][0]["path"].as_str().ok_or("path")?);
        organize(&server, destructive.path(), 1, "destructive").await?;

        let refused = server
            .gallery_delete_image(wire(
                serde_json::json!({"image_id": kept_id, "delete_file": true}),
            )?)
            .await
            .expect_err("the owning gallery is read-only");
        assert_eq!(refused.kind, hkask_types::McpErrorKind::PermissionDenied);
        assert!(refused.message.contains("read-only"), "{}", refused.message);
        assert!(
            kept_path.is_file(),
            "the read-only gallery's file is untouched"
        );
        assert!(server.gallery_store.get_by_id(&kept_id).is_ok());

        let own = payload(
            &server
                .gallery_delete_image(wire(
                    serde_json::json!({"image_index": 0, "delete_file": true}),
                )?)
                .await?,
        );
        assert_eq!(own["file_deleted"], true);
        assert!(!destructive.path().join("zz-0.png").exists());
        Ok(())
    }

    /// expect: An album id that is not an album of the gallery I am working
    /// in is unknown to every album tool; it is never a server fault, an empty
    /// answer, or a quiet success.
    #[tokio::test]
    async fn album_tools_resolve_the_album_within_the_current_gallery()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let first = crate::test_support::contained_tempdir()?;
        let second = crate::test_support::contained_tempdir()?;
        organize(&server, first.path(), 1, "read-only").await?;
        let album = payload(
            &server
                .gallery_create_album(wire(serde_json::json!({"name": "zz-album"}))?)
                .await?,
        );
        let album_id = album["id"].as_str().ok_or("album id")?.to_string();
        let nested = payload(
            &server
                .gallery_create_album(wire(
                    serde_json::json!({"name": "zz-child", "parent_id": album_id}),
                )?)
                .await?,
        );
        assert_eq!(nested["parent_id"], album_id);

        let unknown = serde_json::json!({"image_index": 0, "album_id": "zz-none"});
        for error in [
            server
                .gallery_create_album(wire(
                    serde_json::json!({"name": "zz", "parent_id": "zz-none"}),
                )?)
                .await
                .expect_err("unknown parent"),
            server
                .gallery_move_to_album(wire(unknown.clone())?)
                .await
                .expect_err("unknown album"),
            server
                .gallery_remove_from_album(wire(unknown)?)
                .await
                .expect_err("unknown album"),
            server
                .gallery_list_album_members(wire(serde_json::json!({"album_id": "zz-none"}))?)
                .await
                .expect_err("unknown album"),
            server
                .gallery_delete_album(wire(serde_json::json!({"album_id": "zz-none"}))?)
                .await
                .expect_err("unknown album"),
        ] {
            assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound, "{error:?}");
            assert!(error.message.contains("zz-none"), "{}", error.message);
        }

        // With another gallery active, the first gallery's album is unknown:
        // no cross-gallery membership, no cross-gallery delete.
        organize(&server, second.path(), 1, "read-only").await?;
        let foreign = serde_json::json!({"image_index": 0, "album_id": album_id});
        for error in [
            server
                .gallery_move_to_album(wire(foreign)?)
                .await
                .expect_err("another gallery's album"),
            server
                .gallery_list_album_members(wire(serde_json::json!({"album_id": album_id}))?)
                .await
                .expect_err("another gallery's album"),
            server
                .gallery_delete_album(wire(serde_json::json!({"album_id": album_id}))?)
                .await
                .expect_err("another gallery's album"),
        ] {
            assert_eq!(error.kind, hkask_types::McpErrorKind::NotFound, "{error:?}");
        }
        assert!(
            server
                .gallery_store
                .list_album_members(&album_id)?
                .is_empty()
        );
        organize(&server, first.path(), 0, "read-only").await?;
        assert_eq!(
            payload(
                &server
                    .gallery_list_albums(wire(serde_json::json!({}))?)
                    .await?
            )
            .as_array()
            .map(Vec::len),
            Some(2),
            "the album and its child survived the refused delete"
        );
        Ok(())
    }

    /// expect: A search or listing argument that can only produce an empty
    /// answer is refused; an empty answer means nothing matched.
    #[tokio::test]
    async fn search_and_listing_bounds_are_refused_not_answered_empty()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 2, "read-only").await?;
        for arguments in [
            serde_json::json!({"query": "zz", "limit": 0}),
            serde_json::json!({"query": "zz", "limit": 101}),
            serde_json::json!({"query": "zz", "min_similarity": 7.5}),
            serde_json::json!({"query": "zz", "tag_types": ["zz-bogus"]}),
            serde_json::json!({"query": "zz", "image_index": 1}),
            serde_json::json!({"query": "zz", "mode": "semantic", "tag_types": ["tag"]}),
        ] {
            let error = server
                .gallery_search(wire(arguments.clone())?)
                .await
                .expect_err("refused");
            assert_eq!(
                error.kind,
                hkask_types::McpErrorKind::InvalidArgument,
                "{arguments}: {error:?}"
            );
        }
        for arguments in [
            serde_json::json!({"limit": 0}),
            serde_json::json!({"limit": 501}),
        ] {
            let error = server
                .gallery_list_assets(wire(arguments)?)
                .await
                .expect_err("refused");
            assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        }
        for arguments in [
            serde_json::json!({"count": 0}),
            serde_json::json!({"per_period": 0}),
        ] {
            let error = server
                .gallery_timeline(wire(arguments)?)
                .await
                .expect_err("refused");
            assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        }
        let faces = server
            .face_list(wire(serde_json::json!({"status": "vaild"}))?)
            .await
            .expect_err("a status outside the set is refused");
        assert_eq!(faces.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(
            faces.message.contains("valid, rejected"),
            "{}",
            faces.message
        );
        Ok(())
    }

    /// expect: Images with no readable capture date are grouped under one
    /// honest name, and a dated image lands in its year, month and decade.
    #[tokio::test]
    async fn timeline_groups_undated_images_under_one_name()
    -> Result<(), Box<dyn std::error::Error>> {
        for (period, date, expected) in [
            ("year", Some("2019:07:04 10:00:00"), "2019"),
            ("month", Some("2019:07:04 10:00:00"), "2019-07"),
            ("decade", Some("2019:07:04 10:00:00"), "2010s"),
            ("month", Some("2019-07-04T10:00:00"), "2019-07"),
            ("year", None, "undated"),
            ("month", None, "undated"),
            ("decade", None, "undated"),
            ("year", Some("unknown"), "undated"),
            ("decade", Some("19"), "undated"),
        ] {
            assert_eq!(
                timeline_period_key(period, date),
                expected,
                "{period} {date:?}"
            );
        }
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 2, "read-only").await?;
        let timeline = payload(
            &server
                .gallery_timeline(wire(serde_json::json!({}))?)
                .await?,
        );
        assert_eq!(timeline["periods"][0]["period"], "undated");
        assert_eq!(timeline["periods"][0]["total_images"], 2);
        Ok(())
    }

    /// dcterms:identifier: `MediaServer::gallery_timeline`
    /// expect: Photographs are grouped by the date they were taken.
    /// pre: two photographs carrying EXIF capture dates in 2019 and 2023, and one image with none.
    /// post: the year timeline is 2023, 2019, undated; the month and decade timelines name
    /// 2023-11, 2019-07 and the 2020s, 2010s.
    /// [P1] Constraining: the capture date used to be read as text from a reader that parses it
    /// into a datetime, so every image in every gallery was undated.
    #[tokio::test]
    async fn timeline_groups_photographs_by_capture_date() -> Result<(), Box<dyn std::error::Error>>
    {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        crate::test_support::jpeg_with_capture_date(
            &dir.path().join("zz-2019.jpg"),
            "2019:07:04 10:00:00",
        );
        crate::test_support::jpeg_with_capture_date(
            &dir.path().join("zz-2023.jpg"),
            "2023:11:30 23:59:59",
        );
        organize(&server, dir.path(), 1, "read-only").await?;
        for (period, expected) in [
            ("year", ["undated", "2023", "2019"]),
            ("month", ["undated", "2023-11", "2019-07"]),
            ("decade", ["undated", "2020s", "2010s"]),
        ] {
            let timeline = payload(
                &server
                    .gallery_timeline(wire(serde_json::json!({"period": period}))?)
                    .await?,
            );
            let periods: Vec<&str> = timeline["periods"]
                .as_array()
                .ok_or("periods")?
                .iter()
                .filter_map(|entry| entry["period"].as_str())
                .collect();
            assert_eq!(periods, expected, "{period}: {timeline}");
        }
        Ok(())
    }

    /// expect: Naming a face group that no detected face carries tells me so;
    /// a registered reference face needs a real name.
    #[tokio::test]
    async fn naming_or_registering_nothing_is_refused() -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 1, "read-only").await?;
        // MD-C7: retired free-text `name` field is rejected at deserialization,
        // and calling without `face_id` is refused.
        assert!(
            wire::<GalleryNameFaceRequest>(serde_json::json!({
                "face_group": 42, "name": "Zz Probe"
            }))
            .is_err(),
            "retired free-text name field must be rejected"
        );
        let missing_id = server
            .gallery_name_face(wire(serde_json::json!({"face_group": 42}))?)
            .await
            .expect_err("face_id is required");
        assert_eq!(missing_id.kind, hkask_types::McpErrorKind::InvalidArgument);
        let unknown_id = server
            .gallery_name_face(wire(
                serde_json::json!({"face_group": 42, "face_id": "nonexistent-face-id"}),
            )?)
            .await
            .expect_err("unknown face_id is not_found");
        assert_eq!(unknown_id.kind, hkask_types::McpErrorKind::NotFound);
        let blank = server
            .face_register(wire(serde_json::json!({
                "image_index": 0, "first_name": "  ", "last_name": "", "force": true,
            }))?)
            .await
            .expect_err("a blank name is refused");
        assert_eq!(blank.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert_eq!(
            payload(&server.face_list(wire(serde_json::json!({}))?).await?)["count"],
            0
        );
        Ok(())
    }

    /// expect: Face naming is scoped to one image's image-local face_index;
    /// another image's face_index 0 is untouched, and an already-named face
    /// is skipped unless rename is explicit.
    #[tokio::test]
    async fn face_naming_is_image_scoped_and_skips_already_named()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 2, "read-only").await?;
        let gallery = server.access_gallery()?;
        let assets = server
            .gallery_store
            .list_assets(&gallery.gallery_id, 0, 10)?;
        assert_eq!(assets.len(), 2);
        let tag_a = server.gallery_store.tag_image(
            &assets[0].id,
            "face",
            &serde_json::json!({"face_index": 0, "bbox": [1, 2, 3, 4]}).to_string(),
            0.85,
            "vision",
        )?;
        let tag_b = server.gallery_store.tag_image(
            &assets[1].id,
            "face",
            &serde_json::json!({"face_index": 0, "bbox": [5, 6, 7, 8]}).to_string(),
            0.85,
            "vision",
        )?;
        let face =
            server
                .gallery_store
                .register_face("Alice", "Example", &assets[0].id, "valid", "")?;

        // face_index is image-local: a bare face_group is refused rather
        // than rewriting every image's first face.
        let error = server
            .gallery_name_face(wire(serde_json::json!({
                "face_group": 0, "face_id": face.id,
            }))?)
            .await
            .expect_err("gallery-wide group naming must be refused");
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(error.message.contains("image-local"), "{}", error.message);

        let named = payload(
            &server
                .gallery_name_face(wire(serde_json::json!({
                    "face_group": 0, "image_index": 0, "face_id": face.id,
                }))?)
                .await?,
        );
        assert_eq!(named["status"], "named");
        assert_eq!(named["images_updated"], 1);

        let a_tags = server.gallery_store.get_tags(&assets[0].id)?;
        let b_tags = server.gallery_store.get_tags(&assets[1].id)?;
        let a_face = a_tags
            .iter()
            .find(|tag| tag.id == tag_a.id)
            .ok_or("image A face tag")?;
        let b_face = b_tags
            .iter()
            .find(|tag| tag.id == tag_b.id)
            .ok_or("image B face tag")?;
        assert!(a_face.value.contains("Alice Example"));
        assert!(
            !b_face.value.contains("Alice"),
            "the other image's face_index 0 must be untouched: {}",
            b_face.value
        );
        assert_eq!(
            b_face.value,
            serde_json::json!({"face_index": 0, "bbox": [5, 6, 7, 8]}).to_string()
        );

        // Re-naming without rename=true skips the already-named tag.
        let again = payload(
            &server
                .gallery_name_face(wire(serde_json::json!({
                    "face_group": 0, "image_index": 0, "face_id": face.id,
                }))?)
                .await?,
        );
        assert_eq!(again["status"], "already_named");
        assert_eq!(again["images_updated"], 0);

        // Explicit rename overwrites the same image's tag only.
        let renamed = payload(
            &server
                .gallery_name_face(wire(serde_json::json!({
                    "face_group": 0, "image_index": 0, "face_id": face.id, "rename": true,
                }))?)
                .await?,
        );
        assert_eq!(renamed["status"], "named");
        assert_eq!(renamed["images_updated"], 1);

        // The exact-tag arm does not need an image-local group: the tag id
        // already names one face, and the response leaves face_group null.
        let tag_named = payload(
            &server
                .gallery_name_face(wire(serde_json::json!({
                    "face_tag_id": tag_b.id, "face_id": face.id, "rename": true,
                }))?)
                .await?,
        );
        assert_eq!(tag_named["status"], "named");
        assert_eq!(tag_named["face_group"], serde_json::Value::Null);
        let b_tags = server.gallery_store.get_tags(&assets[1].id)?;
        let b_face = b_tags
            .iter()
            .find(|tag| tag.id == tag_b.id)
            .ok_or("image B face tag")?;
        assert!(b_face.value.contains("Alice Example"));
        Ok(())
    }

    /// expect: An imported recording is hashed without being held in memory,
    /// and its declared kind matches what the file is.
    /// pre: a real wav (audio only) inside an organized gallery.
    /// post: media_type video is refused naming the real kind; audio imports
    /// with the same SHA-256 and size a whole-file read gives.
    #[tokio::test]
    async fn imported_media_is_hashed_in_blocks_and_its_kind_is_checked()
    -> Result<(), Box<dyn std::error::Error>> {
        use sha2::Digest;
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 1, "read-only").await?;
        let wav = dir.path().join("zz-tone.wav");
        let made = tokio::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=90",
            ])
            .args(["-ar", "44100", "-ac", "2"])
            .arg(&wav)
            .output()
            .await?;
        assert!(made.status.success(), "wav fixture generated");
        let bytes = std::fs::read(&wav)?;
        assert!(bytes.len() > 3 * 1024 * 1024, "spans several hash blocks");

        let mislabelled = server
            .gallery_add_media(wire(
                serde_json::json!({"path": wav, "media_type": "video"}),
            )?)
            .await
            .expect_err("a wav is not video");
        assert_eq!(mislabelled.kind, hkask_types::McpErrorKind::InvalidArgument);
        assert!(
            mislabelled.message.contains("is audio"),
            "{}",
            mislabelled.message
        );

        let imported = payload(
            &server
                .gallery_add_media(wire(
                    serde_json::json!({"path": wav, "media_type": "audio"}),
                )?)
                .await?,
        );
        assert_eq!(
            imported["hash"],
            format!("{:x}", sha2::Sha256::digest(&bytes))
        );
        assert_eq!(imported["size_bytes"], bytes.len());
        assert_eq!(imported["media_type"], "audio");

        let directory = server
            .gallery_add_media(wire(
                serde_json::json!({"path": dir.path(), "media_type": "audio"}),
            )?)
            .await
            .expect_err("a directory is not a media file");
        assert_eq!(directory.kind, hkask_types::McpErrorKind::InvalidArgument);
        let missing = server
            .gallery_add_media(wire(
                serde_json::json!({"path": dir.path().join("zz-none.wav"), "media_type": "audio"}),
            )?)
            .await
            .expect_err("a missing file is named");
        assert_eq!(missing.kind, hkask_types::McpErrorKind::NotFound);
        Ok(())
    }

    /// expect: What a tool's schema says it accepts, the tool accepts; what
    /// the schema leaves out, the tool refuses naming the same list.
    /// pre: one organized gallery of two images.
    /// post: for each enumerated vocabulary, every listed value passes the
    /// handler's vocabulary check (the call may fail later for another
    /// reason, never as an unknown value) and an unlisted value is refused
    /// with every listed value in the message.
    /// [P1] Constraining: the schemas were enumerated from constants while the
    /// handlers matched their own string literals; adding a value to one side
    /// would have advertised something the tool refuses.
    #[tokio::test]
    async fn every_enumerated_value_is_accepted_by_its_handler()
    -> Result<(), Box<dyn std::error::Error>> {
        let server = research_server();
        let dir = crate::test_support::contained_tempdir()?;
        organize(&server, dir.path(), 2, "read-only").await?;
        let asset = payload(
            &server
                .gallery_list_assets(wire(serde_json::json!({}))?)
                .await?,
        )["assets"][0]["id"]
            .as_str()
            .ok_or("asset id")?
            .to_string();
        let enumerated = |tool: &str, field: &str| -> Vec<String> {
            let property = &live_input_schema(tool)["properties"][field];
            property
                .get("enum")
                .or_else(|| property["anyOf"][0].get("enum"))
                .or_else(|| property["anyOf"][0]["items"].get("enum"))
                .and_then(|values| values.as_array())
                .unwrap_or_else(|| panic!("{tool}.{field} is not enumerated"))
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        };
        // (tool, field, arguments with the field set to the value). gallery_analyze,
        // gallery_search semantic mode and describe_image reach a paid port after the
        // vocabulary check: research_server's port panics on inference, so they are
        // exercised only through an argument that is refused after the check.
        type Call = Box<dyn Fn(&str) -> serde_json::Value>;
        let calls: Vec<(&str, &str, Call)> = vec![
            (
                "gallery_organize",
                "mode",
                Box::new({
                    let dir = dir.path().to_path_buf();
                    move |value| serde_json::json!({"path": dir, "mode": value})
                }),
            ),
            (
                "gallery_search",
                "tag_types",
                Box::new(|value| serde_json::json!({"query": "zz", "tag_types": [value]})),
            ),
            (
                "gallery_timeline",
                "period",
                Box::new(|value| serde_json::json!({"period": value})),
            ),
            (
                "face_list",
                "status",
                Box::new(|value| serde_json::json!({"status": value})),
            ),
            (
                "gallery_annotation_create",
                "kind",
                Box::new({
                    let asset = asset.clone();
                    move |value| serde_json::json!({"gallery_asset_id": asset, "kind": value, "value": "zz"})
                }),
            ),
            (
                "gallery_add_media",
                "media_type",
                Box::new(
                    |value| serde_json::json!({"path": "/nonexistent/zz.mp4", "media_type": value}),
                ),
            ),
            (
                "gallery_analyze",
                "mode",
                Box::new(|value| serde_json::json!({"mode": value, "max_images": 0})),
            ),
            (
                "gallery_analyze",
                "pipelines",
                Box::new(|value| serde_json::json!({"pipelines": [value], "max_images": 0})),
            ),
            (
                "gallery_search",
                "mode",
                Box::new(|value| serde_json::json!({"query": " ", "mode": value})),
            ),
            (
                "describe_image",
                "style",
                Box::new(
                    |value| serde_json::json!({"image_url": "ftp://zz.invalid/zz.png", "style": value}),
                ),
            ),
            (
                "image_create_collage",
                "layout",
                Box::new(
                    |value| serde_json::json!({"image_indices": [0, 1], "layout": value, "canvas_size": "1x1"}),
                ),
            ),
        ];
        for (tool, field, arguments) in &calls {
            let values = enumerated(tool, field);
            assert!(!values.is_empty(), "{tool}.{field}");
            let mut probes: Vec<(String, bool)> =
                values.iter().map(|value| (value.clone(), true)).collect();
            probes.push(("zz-not-listed".to_string(), false));
            for (value, listed) in probes {
                let arguments = arguments(&value);
                let outcome = match *tool {
                    "gallery_organize" => server.gallery_organize(wire(arguments)?).await,
                    "gallery_search" => server.gallery_search(wire(arguments)?).await,
                    "gallery_timeline" => server.gallery_timeline(wire(arguments)?).await,
                    "face_list" => server.face_list(wire(arguments)?).await,
                    "gallery_annotation_create" => {
                        server.gallery_annotation_create(wire(arguments)?).await
                    }
                    "gallery_add_media" => server.gallery_add_media(wire(arguments)?).await,
                    "gallery_analyze" => server.gallery_analyze(wire(arguments)?).await,
                    "describe_image" => server.describe_image(wire(arguments)?).await,
                    "image_create_collage" => server.image_create_collage(wire(arguments)?).await,
                    other => panic!("no dispatch for {other}"),
                };
                let refused_as_unknown = outcome.as_ref().err().is_some_and(|error| {
                    error.kind == hkask_types::McpErrorKind::InvalidArgument
                        && error.message.starts_with("unknown ")
                });
                if listed {
                    assert!(
                        !refused_as_unknown,
                        "{tool}.{field} lists '{value}' but the handler refuses it: {outcome:?}"
                    );
                } else {
                    let error = outcome.expect_err("an unlisted value is refused");
                    assert_eq!(
                        error.kind,
                        hkask_types::McpErrorKind::InvalidArgument,
                        "{tool}.{field}: {error:?}"
                    );
                    for listed_value in &values {
                        assert!(
                            error.message.contains(listed_value.as_str()),
                            "{tool}.{field} refusal omits '{listed_value}': {}",
                            error.message
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// expect: Every gallery, face and image tool refuses an argument it does
    /// not declare and enumerates its closed vocabularies in its schema.
    #[test]
    fn gallery_tools_have_closed_schemas_and_enumerated_vocabularies() {
        let misspelled = wire::<GalleryListAssetsRequest>(serde_json::json!({"ofset": 1}))
            .err()
            .expect("an undeclared key is refused");
        assert!(misspelled.to_string().contains("ofset"), "{misspelled}");
        assert!(
            wire::<GallerySearchRequest>(serde_json::json!({"query": "zz", "tag_type": ["tag"]}))
                .is_err(),
            "tag_type (singular) must not search unfiltered"
        );
        assert!(wire::<NoArguments>(serde_json::json!({})).is_ok());
        assert!(
            wire::<NoArguments>(serde_json::json!({"gallery_id": "zz"})).is_err(),
            "gallery_status takes no arguments: one that names a gallery must not be dropped"
        );
        let closed = [
            "gallery_organize",
            "gallery_status",
            "gallery_search",
            "gallery_refresh",
            "gallery_analyze",
            "gallery_name_face",
            "gallery_timeline",
            "gallery_lineage",
            "gallery_list_assets",
            "gallery_asset_detail",
            "gallery_delete_image",
            "gallery_add_media",
            "gallery_create_album",
            "gallery_list_albums",
            "gallery_move_to_album",
            "gallery_remove_from_album",
            "gallery_delete_album",
            "gallery_list_album_members",
            "gallery_annotation_create",
            "gallery_annotation_list",
            "gallery_annotation_update",
            "gallery_annotation_delete",
            "face_validate",
            "face_register",
            "face_scan_folder",
            "face_list",
            "face_remove",
            "describe_image",
            "image_create_collage",
        ];
        for tool in closed {
            assert_eq!(
                live_input_schema(tool)["additionalProperties"],
                serde_json::json!(false),
                "{tool} schema must be closed"
            );
        }
        let enumerated = |tool: &str, field: &str| {
            let property = &live_input_schema(tool)["properties"][field];
            property
                .get("enum")
                .or_else(|| property["anyOf"][0].get("enum"))
                .or_else(|| property["anyOf"][0]["items"].get("enum"))
                .cloned()
                .unwrap_or_else(|| panic!("{tool}.{field} is not enumerated: {property}"))
        };
        assert_eq!(
            enumerated("gallery_organize", "mode"),
            serde_json::json!(crate::types::GALLERY_MODES)
        );
        assert_eq!(
            enumerated("gallery_search", "mode"),
            serde_json::json!(crate::types::SEARCH_MODES)
        );
        assert_eq!(
            enumerated("gallery_search", "tag_types"),
            serde_json::json!(TAG_TYPES)
        );
        assert_eq!(
            enumerated("gallery_analyze", "mode"),
            serde_json::json!(crate::types::ANALYZE_MODES)
        );
        assert_eq!(
            enumerated("gallery_analyze", "pipelines"),
            serde_json::json!(ANALYSIS_PIPELINES)
        );
        assert_eq!(
            enumerated("gallery_timeline", "period"),
            serde_json::json!(crate::types::TIMELINE_PERIODS)
        );
        assert_eq!(
            enumerated("gallery_add_media", "media_type"),
            serde_json::json!(crate::types::IMPORT_MEDIA_TYPES)
        );
        assert_eq!(
            enumerated("gallery_annotation_create", "kind"),
            serde_json::json!(crate::types::ANNOTATION_KINDS)
        );
        assert_eq!(
            enumerated("face_list", "status"),
            serde_json::json!(FACE_STATUSES)
        );
        assert_eq!(
            enumerated("describe_image", "style"),
            serde_json::json!(CAPTION_STYLES)
        );
        assert_eq!(
            enumerated("image_create_collage", "layout"),
            serde_json::json!(crate::tools::processing::COLLAGE_LAYOUTS)
        );
    }

    #[tokio::test]
    async fn describe_image_accepts_inline_data_uris() -> Result<(), Box<dyn std::error::Error>> {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let prior = std::env::var(crate::models::VISION_ENV).ok();
        unsafe { std::env::set_var(crate::models::VISION_ENV, "OpenRouter/test-vision") };
        let _env = VisionEnvGuard(prior);

        let dir = crate::test_support::contained_tempdir()?;
        let image = dir.path().join("pixel.png");
        image::RgbImage::from_pixel(2, 2, image::Rgb([7, 8, 9])).save(&image)?;
        let bytes = std::fs::read(&image)?;
        let data_uri = format!(
            "data:image/png;base64,{}",
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes)
        );
        let store = GalleryStore::from_driver(SqliteDriver::in_memory_driver())?;
        let server = MediaServer::new(
            hkask_types::WebID::new(),
            Arc::new(DescribeVision),
            Arc::new(Mutex::new(None)),
            Arc::new(store),
            templates::create_env().expect("templates"),
            FfmpegRunner::detect(),
            YtDlpRunner::detect(),
            jobs::new_job_store(),
            None,
            Default::default(),
        );
        let result = server
            .describe_image(wire(
                serde_json::json!({"image_url": data_uri, "style": "descriptive"}),
            )?)
            .await?;
        assert_eq!(payload(&result)["description"], "a tiny image");
        Ok(())
    }

    /// dcterms:identifier: `MediaServer::describe_image`
    /// expect: A style the caption template has no branch for is refused
    /// before anything is sent to the vision model.
    #[tokio::test]
    async fn describe_image_refuses_an_unknown_style_before_inference()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = crate::test_support::contained_tempdir()?;
        let image = dir.path().join("zz.png");
        image::RgbImage::new(2, 2).save(&image)?;
        // research_server's port panics on any inference call.
        let error = research_server()
            .describe_image(wire(
                serde_json::json!({"image_url": image, "style": "haiku"}),
            )?)
            .await
            .expect_err("unknown style");
        assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
        for style in CAPTION_STYLES {
            assert!(error.message.contains(style), "{}", error.message);
        }
        Ok(())
    }
}

/// Group caption tags by image id, preserving first-seen order. Tag rows
/// arrive ordered by `created_at`, so one image's captions need not be
/// adjacent; grouping by id keeps semantic candidates unique per image.
fn group_caption_candidates(
    all_tags: &[(crate::gallery::TagRecord, String)],
) -> Vec<(String, String)> {
    let mut by_image: std::collections::HashMap<String, (String, Vec<String>)> =
        std::collections::HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for (tag, path) in all_tags {
        if tag.tag_type != "caption" {
            continue;
        }
        let entry = by_image.entry(tag.image_id.clone()).or_insert_with(|| {
            order.push(tag.image_id.clone());
            (path.clone(), Vec::new())
        });
        entry.1.push(tag.value.clone());
    }
    order
        .into_iter()
        .filter_map(|image_id| by_image.remove(&image_id))
        .map(|(path, captions)| (path, captions.join(" ")))
        .collect()
}
