//! Source-linked processing and presentation tools.
use crate::*;

#[cfg(test)]
#[derive(Clone)]
pub(crate) struct LocalVideoValidationGate {
    pub(crate) entered: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) resume: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) bypass_dns: bool,
}

#[cfg(test)]
static LOCAL_VIDEO_VALIDATION_GATE: std::sync::LazyLock<
    std::sync::Mutex<Option<LocalVideoValidationGate>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

#[cfg(test)]
pub(crate) struct LocalVideoValidationGateGuard;

#[cfg(test)]
impl Drop for LocalVideoValidationGateGuard {
    fn drop(&mut self) {
        match LOCAL_VIDEO_VALIDATION_GATE.lock() {
            Ok(mut gate) => *gate = None,
            Err(error) => tracing::warn!(
                target: "hkask.mcp.media",
                %error,
                "Failed to clear local-video validation test gate"
            ),
        }
    }
}

#[cfg(test)]
pub(crate) fn install_local_video_validation_gate(
    gate: LocalVideoValidationGate,
) -> Result<LocalVideoValidationGateGuard, MediaError> {
    let mut installed = LOCAL_VIDEO_VALIDATION_GATE
        .lock()
        .map_err(|error| MediaError::Io(format!("local-video validation gate lock: {error}")))?;
    *installed = Some(gate);
    Ok(LocalVideoValidationGateGuard)
}

#[cfg(test)]
async fn pause_after_local_video_admission() -> Result<bool, McpToolError> {
    let gate = LOCAL_VIDEO_VALIDATION_GATE
        .lock()
        .map_err(|error| {
            McpToolError::internal(format!("local-video validation gate lock: {error}"))
        })?
        .clone();
    let Some(gate) = gate else {
        return Ok(false);
    };
    gate.entered.notify_one();
    gate.resume.notified().await;
    Ok(gate.bypass_dns)
}

#[derive(serde::Serialize)]
struct ClipEffectiveParams<'a> {
    source: &'a str,
    start_sec: f32,
    end_sec: f32,
    duration_sec: f32,
}

#[derive(serde::Serialize)]
struct GifEffectiveParams<'a> {
    source: &'a str,
    start_sec: f32,
    duration_sec: f32,
    width: u32,
    fps: u32,
}

#[derive(serde::Serialize)]
struct CaptionEffectiveParams<'a> {
    source: &'a str,
    text: &'a str,
    position: &'a str,
    font_size: u32,
}

#[derive(serde::Serialize)]
struct ConcatEffectiveParams<'a> {
    sources: &'a [String],
}

#[derive(serde::Serialize)]
struct CollageEffectiveParams {
    layout: String,
    image_count: usize,
    cols: u32,
    rows: u32,
    canvas_width: u32,
    canvas_height: u32,
    spacing: u32,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
enum LocalVideoEffectiveParams<'a> {
    Clip(ClipEffectiveParams<'a>),
    Gif(GifEffectiveParams<'a>),
    Caption(CaptionEffectiveParams<'a>),
    Concat(ConcatEffectiveParams<'a>),
}

impl LocalVideoEffectiveParams<'_> {
    const fn op(&self) -> &'static str {
        match self {
            Self::Clip(_) => "video_clip",
            Self::Gif(_) => "video_to_gif",
            Self::Caption(_) => "video_add_caption",
            Self::Concat(_) => "video_concat",
        }
    }

    const fn status(&self) -> &'static str {
        match self {
            Self::Clip(_) => "clipped",
            Self::Gif(_) => "converted",
            Self::Caption(_) => "captioned",
            Self::Concat(_) => "concatenated",
        }
    }

    const fn format(&self) -> crate::assets::LocalMediaFormat {
        match self {
            Self::Gif(_) => crate::assets::LocalMediaFormat::Gif,
            Self::Clip(_) | Self::Caption(_) | Self::Concat(_) => {
                crate::assets::LocalMediaFormat::Mp4
            }
        }
    }
}

pub const COLLAGE_LAYOUTS: [&str; 4] = ["grid", "horizontal", "vertical", "masonry"];
/// Largest collage edge. 8192 x 8192 RGBA is 256 MiB, composed in memory.
const MAX_COLLAGE_EDGE: u32 = 8192;
const MAX_COLLAGE_ITEMS: usize = 9;

/// Parse `WIDTHxHEIGHT` and check that every cell keeps at least one pixel
/// after spacing. An unparseable size used to fall back to 1200x900 without
/// saying so, and a canvas smaller than its spacing wrapped the unsigned cell
/// arithmetic into a resize of terabytes, which aborted the server process.
fn collage_canvas(
    canvas_size: &str,
    cols: u32,
    rows: u32,
    spacing: u32,
) -> Result<(u32, u32), McpToolError> {
    let parsed = canvas_size.split_once('x').and_then(|(width, height)| {
        Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?))
    });
    let Some((width, height)) = parsed else {
        return Err(McpToolError::invalid_argument(format!(
            "canvas_size must be WIDTHxHEIGHT in pixels (for example 1200x900), got '{canvas_size}'"
        )));
    };
    if !(1..=MAX_COLLAGE_EDGE).contains(&width) || !(1..=MAX_COLLAGE_EDGE).contains(&height) {
        return Err(McpToolError::invalid_argument(format!(
            "canvas_size edges must be between 1 and {MAX_COLLAGE_EDGE} pixels, got {width}x{height}"
        )));
    }
    // Mirrors compose_collage_grid: a cell is (edge - spacing * (n + 1)) / n,
    // and the image drawn in it is the cell minus one more spacing.
    let cell = |edge: u32, count: u32| {
        u64::from(edge)
            .checked_sub(u64::from(spacing) * (u64::from(count) + 1))
            .map(|free| free / u64::from(count))
            .filter(|cell| *cell > u64::from(spacing))
    };
    if cell(width, cols).is_none() || cell(height, rows).is_none() {
        return Err(McpToolError::invalid_argument(format!(
            "a {width}x{height} canvas leaves no room for {cols} columns and {rows} rows with spacing {spacing}; enlarge canvas_size or reduce spacing"
        )));
    }
    Ok((width, height))
}

/// Compose a collage grid: dark canvas, cells sized by `cols`/`rows` and
/// `spacing`, each image scaled to its cell (Lanczos3) and centered.
/// Shared by the collage tool and its composition test — the grid math is
/// the tested contract, so it lives once.
pub(crate) fn compose_collage_grid(
    images: &[image::DynamicImage],
    cols: u32,
    rows: u32,
    canvas_w: u32,
    canvas_h: u32,
    spacing: u32,
) -> image::DynamicImage {
    let cell_w = (canvas_w - spacing * (cols + 1)) / cols;
    let cell_h = (canvas_h - spacing * (rows + 1)) / rows;

    let mut canvas = image::DynamicImage::new_rgba8(canvas_w, canvas_h);
    let bg = image::Rgba([30u8, 30u8, 30u8, 255u8]);
    for pixel in canvas
        .as_mut_rgba8()
        .expect("canvas was created as RGBA8")
        .pixels_mut()
    {
        *pixel = bg;
    }

    for (i, img) in images.iter().enumerate() {
        let col = i as u32 % cols;
        let row = i as u32 / cols;

        let scaled = img.resize_exact(
            cell_w.saturating_sub(spacing),
            cell_h.saturating_sub(spacing),
            image::imageops::FilterType::Lanczos3,
        );

        let x = spacing
            + col * (cell_w + spacing)
            + (cell_w.saturating_sub(spacing) - scaled.width()) / 2;
        let y = spacing
            + row * (cell_h + spacing)
            + (cell_h.saturating_sub(spacing) - scaled.height()) / 2;

        image::imageops::overlay(&mut canvas, &scaled, x as i64, y as i64);
    }
    canvas
}

/// What `video_caption` can be asked to write. The prompt template has one
/// branch per entry and none for anything else: an unlisted style rendered
/// a prompt with no instruction and was still sent to the provider.
pub const VIDEO_CAPTION_STYLES: [&str; 3] = ["descriptive", "summary", "hashtags"];

fn optional_video_caption_style_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"anyOf": [{"type": "string", "enum": VIDEO_CAPTION_STYLES}, {"type": "null"}]})
}

/// Largest GIF width. The scaled frame is held decoded: width x height x 4
/// bytes, so the collage's edge bound applies for the same reason.
const MAX_GIF_WIDTH: u32 = MAX_COLLAGE_EDGE;
/// A GIF frame delay is a whole number of hundredths of a second.
const MAX_GIF_FPS: u32 = 100;

/// Probe a source a video tool is about to decode: it must be media and
/// hold a video stream. `path` is what ffprobe opens (the source, or its
/// private snapshot); a refusal names `source`, the caller's argument.
pub(crate) async fn require_video_stream(
    ffmpeg: &FfmpegRunner,
    source: &str,
    path: &str,
    operation: &str,
) -> Result<crate::video::ffmpeg::VideoProbeInfo, McpToolError> {
    let probe = ffmpeg.probe(path).await.map_err(|error| match error {
        // ffprobe's reason names what it opened; when that is the private
        // snapshot, the caller is told about the file it named instead.
        MediaError::NotMedia { reason, .. } => map_media_error(MediaError::NotMedia {
            input: source.to_string(),
            reason: if path == source {
                reason
            } else {
                reason.replace(path, source)
            },
        }),
        other => map_media_error(other),
    })?;
    // The caller named a file of the wrong kind: `invalid_argument`, the
    // kind the regulation ledger leaves out of the tool's success rate
    // (`is_not_tool_fault_kind`), like `NotMedia` and `RangeOutsideMedia`.
    // As `failed_precondition` every audio file handed to a video tool
    // counted as a failing tool call (operator decision 2026-11-13).
    if !probe.has_video_stream {
        return Err(McpToolError::invalid_argument(format!(
            "{operation} requires a video stream; {source} has none"
        )));
    }
    Ok(probe)
}

/// Captioning is explicitly bounded visual sampling, not whole-recording analysis.
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SampledVideoCaptionRequest {
    pub video_url: String,
    /// What to write: "descriptive" (default), "summary" or "hashtags".
    #[serde(default)]
    #[schemars(schema_with = "optional_video_caption_style_schema")]
    pub style: Option<String>,
    /// Minimum separation between selected source frames in seconds.
    #[serde(default = "caption_interval")]
    pub interval_sec: f32,
    /// Maximum number of sampled frames sent for visual analysis.
    #[serde(default = "caption_frame_limit")]
    pub max_frames: u32,
}

fn caption_interval() -> f32 {
    2.0
}
fn caption_frame_limit() -> u32 {
    10
}

fn validate_sampling(interval_sec: f32, max_frames: u32) -> Result<(), McpToolError> {
    if !interval_sec.is_finite() || interval_sec <= 0.0 {
        return Err(McpToolError::invalid_argument(
            "interval_sec must be finite and greater than 0",
        ));
    }
    validate_item_count(
        "max_frames",
        max_frames as usize,
        1,
        hkask_media::media_limits::MAX_EXTRACTED_FRAMES as usize,
    )
}

/// Hash the source and hand the processing path one readable path. A local
/// source is hashed by streaming and read in place — no copy is made (the
/// operator-ruled change, 2026-11-14: copying a 1.1 GB source cost 1676 ms
/// per call where the streaming hash of the original costs ~116 ms) — and
/// only a URL is downloaded into a private snapshot file. `pub(crate)`: the
/// media layer passes reuse the capture/stamping machinery (source_sha256
/// identity + publish params) for their sampled frames.
pub(crate) struct SourceSnapshot {
    file: Option<tempfile::NamedTempFile>,
    local_path: Option<std::path::PathBuf>,
    pub(crate) identity: serde_json::Value,
}

impl SourceSnapshot {
    pub(crate) async fn capture(store: &GalleryStore, source: &str) -> Result<Self, McpToolError> {
        use sha2::Digest;
        use std::io::{Read, Write};
        let mut hasher = sha2::Sha256::new();
        let canonical: Option<std::path::PathBuf>;
        let file: Option<tempfile::NamedTempFile>;
        let local_path: Option<std::path::PathBuf>;
        if crate::is_local_media_path(source) {
            let path = std::path::Path::new(source.strip_prefix("file://").unwrap_or(source))
                .canonicalize()
                .map_err(MediaError::from)
                .map_err(map_media_error)?;
            let mut original = std::fs::File::open(&path)
                .map_err(MediaError::from)
                .map_err(map_media_error)?;
            // Hash streaming over the original: one pass, no copy.
            let mut buffer = [0_u8; 65536];
            loop {
                let read = original
                    .read(&mut buffer)
                    .map_err(MediaError::from)
                    .map_err(map_media_error)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            local_path = Some(path.clone());
            canonical = Some(path);
            file = None;
        } else {
            let mut snapshot = tempfile::NamedTempFile::new()
                .map_err(MediaError::from)
                .map_err(map_media_error)?;
            let bytes = crate::assets::download_asset(source)
                .await
                .map_err(map_media_error)?;
            snapshot
                .write_all(&bytes)
                .map_err(MediaError::from)
                .map_err(map_media_error)?;
            let mut read_back = snapshot
                .reopen()
                .map_err(MediaError::from)
                .map_err(map_media_error)?;
            let mut buffer = [0_u8; 65536];
            loop {
                let read = read_back
                    .read(&mut buffer)
                    .map_err(MediaError::from)
                    .map_err(map_media_error)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
            }
            file = Some(snapshot);
            local_path = None;
            canonical = None;
        }
        let hash = format!("{:x}", hasher.finalize());
        let mut parent_id = None;
        if let Some(path) = &canonical {
            if let Some(gallery) = store
                .containing(path)
                .map_err(crate::error::map_gallery_store_error)?
            {
                let count = store
                    .count_assets(&gallery.id)
                    .map_err(crate::error::map_gallery_store_error)?;
                for offset in (0..count).step_by(100) {
                    for record in store
                        .list_assets(&gallery.id, offset as usize, 100)
                        .map_err(crate::error::map_gallery_store_error)?
                    {
                        if std::path::Path::new(&record.absolute_path) == path
                            && !record.missing
                            && record.hash == hash
                        {
                            parent_id = Some(record.id);
                        }
                    }
                }
            }
        }
        Ok(Self {
            file,
            local_path,
            identity: serde_json::json!({
                "source": source, "source_id": format!("urn:sha256:{hash}"),
                "source_sha256": hash, "parent_image_id": parent_id,
            }),
        })
    }

    pub(crate) fn path(&self) -> String {
        if let Some(path) = &self.local_path {
            return path.to_string_lossy().into_owned();
        }
        self.file
            .as_ref()
            .expect("a snapshot holds either the local original or a private file")
            .path()
            .to_string_lossy()
            .into_owned()
    }
}

/// Capture a remote ffmpeg input through the guarded downloader so the
/// local-only `file,pipe` protocol whitelist sees a private snapshot path.
/// Local inputs are already admitted and read in place; they need no copy.
pub(crate) async fn capture_remote_ffmpeg_input(
    store: &GalleryStore,
    source: &str,
) -> Result<Option<SourceSnapshot>, McpToolError> {
    if crate::is_local_media_path(source) {
        Ok(None)
    } else {
        SourceSnapshot::capture(store, source).await.map(Some)
    }
}

/// The path ffmpeg should open for `source`: the private snapshot when the
/// input was remote, otherwise the caller's local path unchanged.
pub(crate) fn ffmpeg_input_path(source: &str, snapshot: &Option<SourceSnapshot>) -> String {
    snapshot
        .as_ref()
        .map_or_else(|| source.to_string(), SourceSnapshot::path)
}

/// A temporary file or directory removed on drop unless disarmed.
///
/// ffmpeg transport artifacts must not survive cancellation or an early
/// error: a guard held across the await removes them on every path.
pub(crate) struct TempPathGuard {
    path: Option<std::path::PathBuf>,
    recursive: bool,
}

impl TempPathGuard {
    pub(crate) fn file(path: std::path::PathBuf) -> Self {
        Self {
            path: Some(path),
            recursive: false,
        }
    }

    pub(crate) fn dir(path: std::path::PathBuf) -> Self {
        Self {
            path: Some(path),
            recursive: true,
        }
    }

    /// Keep the artifact past this guard's drop (ownership handed off).
    pub(crate) fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        let Some(path) = self.path.take() else {
            return;
        };
        let result = if self.recursive {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if let Err(error) = result
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                target: "hkask.mcp.media.ffmpeg",
                path = %path.display(),
                %error,
                "Failed to remove temporary artifact"
            );
        }
    }
}

fn sampled_coverage(interval_sec: f32, max_frames: u32, timestamps: &[f64]) -> serde_json::Value {
    serde_json::json!({
        "method": "original_frames_minimum_interval_showinfo_pts",
        "requested": { "interval_sec": interval_sec, "max_frames": max_frames,
            "nominal_start_offset_sec": 0.0,
            "nominal_last_sample_offset_sec": f64::from(interval_sec) * f64::from(max_frames - 1) },
        "observed": { "source_pts_sec": timestamps, "first_source_pts_sec": timestamps.first(),
            "last_source_pts_sec": timestamps.last() },
        "limitation": "Sampled visual frames only; intervening and later events, audio, speech, and whole-recording coverage are not assessed. Requested offsets are a sampling plan, not observed timestamps."
    })
}

#[tool_router(router = processing_router, vis = "pub")]
impl MediaServer {
    /// Admission choreography shared by the local-media tools: local
    /// inputs must exist, the test gate observes admission (test builds
    /// only), remote inputs pass DNS validation, and ffmpeg must be
    /// available — in that order, once per tool call. Video tools and the
    /// kind-agnostic clip both pass through here.
    async fn admit_local_media_inputs(&self, urls: &[String]) -> Result<(), McpToolError> {
        for url in urls {
            ensure_local_input_exists(url)?;
        }

        #[cfg(test)]
        let bypass_dns = pause_after_local_video_admission().await?;
        #[cfg(not(test))]
        let bypass_dns = false;
        for url in urls {
            if !crate::is_local_media_path(url) && !bypass_dns {
                validate_tool_url_with_dns(url).await?;
            }
        }
        self.require_ffmpeg()?;
        Ok(())
    }

    #[tool(
        description = "Compose a collage of 1 to 9 images of the current gallery and publish it as a PNG asset. Choose exactly one selection: image_indices (an explicit list, all used), search_terms (fuzzy match on tag text) or similar_to_index (images whose tag text resembles that image's tags); the last two take up to max_items. layout is grid, horizontal, vertical or masonry; canvas_size is WIDTHxHEIGHT up to 8192 per edge."
    )]
    pub async fn image_create_collage(
        &self,
        Parameters(CreateCollageRequest {
            search_terms,
            similar_to_index,
            image_indices,
            max_items,
            layout,
            spacing,
            canvas_size,
        }): Parameters<CreateCollageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "image_create_collage", async {
            let _admission = self.admit_heavy_operation()?;
            crate::tools::gallery::require_one_of("layout", &layout, &COLLAGE_LAYOUTS)?;
            validate_item_count("max_items", max_items, 1, MAX_COLLAGE_ITEMS)?;
            let mode_count =
                search_terms.is_some() as u8 + similar_to_index.is_some() as u8 + image_indices.is_some() as u8;
            if mode_count == 0 {
                return Err(McpToolError::invalid_argument(
                    "Must specify one of: search_terms, similar_to_index, or image_indices.",
                ));
            }
            if mode_count > 1 {
                return Err(McpToolError::invalid_argument(
                    "search_terms, similar_to_index, and image_indices are mutually exclusive. Choose one.",
                ));
            }

            let ga = self.access_gallery().map_err(map_media_error)?;

            let mut paths = Vec::new();

            if let Some(ref terms) = search_terms {
                let all_tags = self
                    .gallery_store
                    .get_all_tags(&ga.gallery_id)
                    .map_err(map_gallery_store_error)?;

                let ranked = crate::tools::gallery::rank_images_by_tag_similarity(
                    &all_tags,
                    terms,
                    0.3,
                    None,
                )
                .into_iter()
                .take(max_items)
                .collect::<Vec<_>>();

                for (rel_path, _score) in &ranked {
                    paths.push(ga.root_path.join(rel_path));
                }
            } else if let Some(ref_idx) = similar_to_index {
                let ref_path = self
                    .resolve_image_path(ref_idx)
                    .map_err(map_media_error)?;
                let ref_image_id = self.resolve_image_id(ref_idx).map_err(map_media_error)?;
                let ref_tags = self
                    .gallery_store
                    .get_tags(&ref_image_id)
                    .map_err(map_gallery_store_error)?;

                let all_tags = self
                    .gallery_store
                    .get_all_tags(&ga.gallery_id)
                    .map_err(map_gallery_store_error)?;

                let ref_rel_path = ref_path
                    .strip_prefix(&ga.root_path)
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| ref_path.to_string_lossy().to_string());
                let terms: Vec<String> = ref_tags.iter().map(|t| t.value.clone()).collect();
                let ranked = crate::tools::gallery::rank_images_by_tag_similarity(
                    &all_tags,
                    &terms,
                    0.3,
                    Some(&ref_rel_path),
                )
                .into_iter()
                .take(max_items.saturating_sub(1))
                .collect::<Vec<_>>();

                paths.push(ref_path);
                for (rel_path, _score) in &ranked {
                    paths.push(ga.root_path.join(rel_path));
                }
            } else if let Some(ref indices) = image_indices {

                // An explicit list is the caller's selection: it is never
                // cut down to max_items (default 6), which used to drop the
                // seventh to ninth image without saying so.
                validate_item_count("image_indices", indices.len(), 1, MAX_COLLAGE_ITEMS)?;
                for idx in indices.iter() {
                    paths.push(self.resolve_image_path(*idx).map_err(map_media_error)?);
                }
            }

            // The arguments were well formed; the gallery holds nothing
            // that matches them.
            if paths.is_empty() {
                return Err(McpToolError::failed_precondition(
                    "no gallery image matches the search terms; tags come from gallery_analyze or gallery_annotation_create",
                ));
            }

            let mut images = Vec::new();
            for path in &paths {
                images.push(image::open(path).map_err(|e| map_image_open_error(path, e))?);
            }

            if images.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "At least one image is required for collage composition",
                ));
            }

            let cols = match layout.as_str() {
                "horizontal" => images.len() as u32,
                "vertical" => 1u32,
                "masonry" => 3u32.min(images.len() as u32),
                "grid" => (images.len() as f64).sqrt().ceil() as u32,
                // Unreachable: the layout was checked against COLLAGE_LAYOUTS
                // on entry, before any image was opened.
                other => {
                    return Err(McpToolError::internal(format!(
                        "collage layout '{other}' is enumerated but has no handler"
                    )));
                }
            };
            let rows = (images.len() as u32).div_ceil(cols);
            let (canvas_w, canvas_h) = collage_canvas(&canvas_size, cols, rows, spacing)?;

            let canvas = compose_collage_grid(&images, cols, rows, canvas_w, canvas_h, spacing);

            // Scratch write consumed by the canonical publication below —
            // the publish path stages the bytes durably, removes the scratch
            // (rollback-armed on every failure path), and returns the durable
            // asset's path with its gallery identity (PR-M2: the collage is no
            // longer the one asset-producing tool outside the storage
            // contract — no bare temp path, no orphan subject to OS cleanup).
            let temp_dir = std::env::temp_dir().join("hkask-media");
            if let Err(error) = std::fs::create_dir_all(&temp_dir) {
                tracing::warn!(
                    target: "hkask.mcp.media",
                    path = %temp_dir.display(),
                    %error,
                    "Failed to create collage scratch directory — the subsequent write will surface the failure"
                );
            }
            let scratch_path = temp_dir.join(format!("collage_{}.png", uuid::Uuid::new_v4()));

            canvas
                .save(&scratch_path)
                .map_err(|e| map_image_open_error(&scratch_path, e))?;

            let effective_params = CollageEffectiveParams {
                layout: layout.clone(),
                image_count: images.len(),
                cols,
                rows,
                canvas_width: canvas_w,
                canvas_height: canvas_h,
                spacing,
            };
            crate::assets::publish_local_media(
                &self.gallery_store,
                &scratch_path,
                "image_create_collage",
                "created",
                crate::assets::LocalMediaFormat::Png,
                &effective_params,
            )
        })
        .await
    }

    // ── Video tools ──────────────────────────────────────────────────────────

    /// expect: My clipped video remains available in the admitted gallery under one stable identity.
    /// [P1] Motivating: user work survives processor and server teardown.
    /// pre: an active gallery exists and `0 <= start_sec < end_sec`.
    /// post: the durable output, gallery row, lineage, result id, and media-block id agree.
    /// [P1] Constraining: any publication failure removes the output and coupled rows.
    #[tool(
        description = "Trim media to specified start/end times using local ffmpeg — a recording with a video stream clips through a keyframe-aligned segment plan (boundary spans re-encode for a frame-exact cut; interior keyframe-aligned GOPs stream-copy) into an MP4. If the segmented output misses the requested duration, retry as one audio/video encode; a recording without one is cut on the sample into a PCM WAV in its own sample format. The route follows the streams the file holds, not its name. A range that starts at or past the end of the recording is refused; one that runs past the end is cut at the end, and end_sec and duration_sec report what was cut."
    )]
    pub async fn video_clip(
        &self,
        Parameters(VideoClipRequest {
            video_url,
            start_sec,
            end_sec,
        }): Parameters<VideoClipRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_clip", async {
            let _admission = self.admit_heavy_operation()?;
            crate::tools::jobs::validate_trim(start_sec, end_sec)?;
            self.admit_local_media_inputs(std::slice::from_ref(&video_url))
                .await?;
            let snapshot = capture_remote_ffmpeg_input(&self.gallery_store, &video_url).await?;
            let input_path = ffmpeg_input_path(&video_url, &snapshot);

            let (output, cut_end_sec) = self
                .ffmpeg
                .clip_bounded(&input_path, start_sec, end_sec)
                .await
                .map_err(map_media_error)?;
            let effective_params = LocalVideoEffectiveParams::Clip(ClipEffectiveParams {
                source: &video_url,
                start_sec,
                end_sec: cut_end_sec,
                duration_sec: cut_end_sec - start_sec,
            });
            // The publication format follows the real output (2026-10-27):
            // audio inputs decode to wav — publishing them as the op's
            // default Mp4 would mislabel the asset's kind and display hint.
            let format = if output.extension().and_then(|ext| ext.to_str()) == Some("wav") {
                crate::assets::LocalMediaFormat::Wav
            } else {
                effective_params.format()
            };
            let mut result = crate::assets::publish_local_media(
                &self.gallery_store,
                &output,
                effective_params.op(),
                effective_params.status(),
                format,
                &effective_params,
            )?;
            // The URL stays in effective_params as provenance; the bytes
            // ffmpeg actually read are identified by the snapshot digest.
            if let Some(hash) = snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.identity.get("source_sha256"))
                .cloned()
            {
                result["source_sha256"] = hash;
            }
            Ok(result)
        })
        .await
    }

    #[tool(
        description = "Convert a video segment to an animated GIF using local ffmpeg and publish it. Defaults: start_sec 0, duration_sec 5, width 480 (height follows the aspect ratio), fps 10. width is 1 to 8192 and fps 1 to 100. The source must hold a video stream and start_sec must lie inside it."
    )]
    pub async fn video_to_gif(
        &self,
        Parameters(VideoToGifRequest {
            video_url,
            start_sec,
            duration_sec,
            width,
            fps,
        }): Parameters<VideoToGifRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_to_gif", async {
            let _admission = self.admit_heavy_operation()?;
            let start = start_sec.unwrap_or(0.0);
            let dur = duration_sec.unwrap_or(5.0);
            let w = width.unwrap_or(480);
            let f = fps.unwrap_or(10);

            // JSON numbers beyond f32 decode to infinity, which ffmpeg
            // rejects only after it has been spawned.
            if !start.is_finite() || !dur.is_finite() || start < 0.0 || dur <= 0.0 {
                return Err(McpToolError::invalid_argument(
                    "start_sec must be finite and >= 0; duration_sec must be finite and > 0",
                ));
            }
            if !(1..=MAX_GIF_WIDTH).contains(&w) {
                return Err(McpToolError::invalid_argument(format!(
                    "width must be between 1 and {MAX_GIF_WIDTH} pixels, got {w}"
                )));
            }
            if !(1..=MAX_GIF_FPS).contains(&f) {
                return Err(McpToolError::invalid_argument(format!(
                    "fps must be between 1 and {MAX_GIF_FPS}, got {f}"
                )));
            }
            self.admit_local_media_inputs(std::slice::from_ref(&video_url))
                .await?;
            let snapshot = capture_remote_ffmpeg_input(&self.gallery_store, &video_url).await?;
            let input_path = ffmpeg_input_path(&video_url, &snapshot);
            let probe =
                require_video_stream(&self.ffmpeg, &video_url, &input_path, "GIF conversion")
                    .await?;
            if start >= probe.duration_secs {
                return Err(map_media_error(MediaError::RangeOutsideMedia {
                    input: video_url.clone(),
                    start_sec: start,
                    duration_secs: probe.duration_secs,
                }));
            }
            let params = GifEffectiveParams {
                source: &video_url,
                start_sec: start,
                duration_sec: dur,
                width: w,
                fps: f,
            };
            let output = self
                .ffmpeg
                .to_gif(
                    &input_path,
                    params.start_sec,
                    params.duration_sec,
                    params.width,
                    params.fps,
                )
                .await
                .map_err(map_media_error)?;
            let effective_params = LocalVideoEffectiveParams::Gif(params);
            crate::assets::publish_local_media(
                &self.gallery_store,
                &output,
                effective_params.op(),
                effective_params.status(),
                effective_params.format(),
                &effective_params,
            )
        })
        .await
    }

    #[tool(
        description = "Draw a text caption over a video using local ffmpeg and publish the result as an MP4. position is top, center or bottom (default bottom); font_size defaults to 24. The text is drawn exactly as written, line breaks included. The source must hold a video stream."
    )]
    pub async fn video_add_caption(
        &self,
        Parameters(VideoAddCaptionRequest {
            video_url,
            text,
            position,
            font_size,
        }): Parameters<VideoAddCaptionRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_add_caption", async {
            let _admission = self.admit_heavy_operation()?;
            let pos = position.as_deref().unwrap_or("bottom");
            let size = font_size.unwrap_or(24);
            crate::tools::gallery::require_one_of(
                "position",
                pos,
                &crate::video::ffmpeg::CAPTION_POSITIONS,
            )?;
            if size == 0 {
                return Err(McpToolError::invalid_argument(
                    "font_size must be greater than 0",
                ));
            }
            if text.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "text is blank: there is no caption to draw",
                ));
            }
            self.admit_local_media_inputs(std::slice::from_ref(&video_url))
                .await?;
            let snapshot = capture_remote_ffmpeg_input(&self.gallery_store, &video_url).await?;
            let input_path = ffmpeg_input_path(&video_url, &snapshot);
            require_video_stream(&self.ffmpeg, &video_url, &input_path, "a caption").await?;
            let params = CaptionEffectiveParams {
                source: &video_url,
                text: &text,
                position: pos,
                font_size: size,
            };
            let output = self
                .ffmpeg
                .add_caption(&input_path, params.text, params.position, params.font_size)
                .await
                .map_err(map_media_error)?;
            let effective_params = LocalVideoEffectiveParams::Caption(params);
            crate::assets::publish_local_media(
                &self.gallery_store,
                &output,
                effective_params.op(),
                effective_params.status(),
                effective_params.format(),
                &effective_params,
            )
        })
        .await
    }

    #[tool(
        description = "Join 2 to 64 video clips end to end, in order, using local ffmpeg and publish the result as an MP4. The clips are joined without re-encoding, so they must agree: each holds a video stream in the same codec, and either all or none hold audio, in the same codec. Corresponding track time bases must match. Incompatible clips are refused by name and the joined duration is checked before publication."
    )]
    pub async fn video_concat(
        &self,
        Parameters(VideoConcatRequest { video_urls }): Parameters<VideoConcatRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_concat", async {
            let _admission = self.admit_heavy_operation()?;
            validate_item_count(
                "video_urls",
                video_urls.len(),
                2,
                hkask_media::media_limits::MAX_CONCAT_ITEMS,
            )?;
            self.admit_local_media_inputs(&video_urls).await?;

            let mut snapshots = Vec::with_capacity(video_urls.len());
            let mut input_paths = Vec::with_capacity(video_urls.len());
            for url in &video_urls {
                let snapshot = capture_remote_ffmpeg_input(&self.gallery_store, url).await?;
                input_paths.push(ffmpeg_input_path(url, &snapshot));
                snapshots.push(snapshot);
            }
            let params = ConcatEffectiveParams {
                sources: &video_urls,
            };
            let output = self
                .ffmpeg
                .concat(&input_paths)
                .await
                .map_err(map_media_error)?;
            let effective_params = LocalVideoEffectiveParams::Concat(params);
            crate::assets::publish_local_media(
                &self.gallery_store,
                &output,
                effective_params.op(),
                effective_params.status(),
                effective_params.format(),
                &effective_params,
            )
        })
        .await
    }

    #[tool(
        description = "Analyze sampled video frames with a vision model. style is descriptive (default), summary or hashtags. Returns requested sampling coverage, actual source-frame timestamps, and explicit visual-only limitations; not whole-recording analysis."
    )]
    pub async fn video_caption(
        &self,
        Parameters(SampledVideoCaptionRequest {
            video_url,
            style,
            interval_sec,
            max_frames,
        }): Parameters<SampledVideoCaptionRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_caption", async {
            let style_str = style.as_deref().unwrap_or("descriptive");
            crate::tools::gallery::require_one_of("style", style_str, &VIDEO_CAPTION_STYLES)?;
            let _admission = self.admit_heavy_operation()?;
            crate::admit_media_source(&video_url).await?;

            validate_sampling(interval_sec, max_frames)?;
            self.require_ffmpeg()?;
            let source = SourceSnapshot::capture(&self.gallery_store, &video_url).await?;
            require_video_stream(&self.ffmpeg, &video_url, &source.path(), "captioning").await?;

            let frames = self
                .ffmpeg
                .extract_keyframes(&source.path(), interval_sec, max_frames)
                .await
                .map_err(map_media_error)?;

            if frames.is_empty() {
                return Err(McpToolError::failed_precondition("No keyframes extracted from video."));
            }

            let mut image_b64s = Vec::new();
            let mut frame_read_failures = Vec::new();
            let mut observed_timestamps = Vec::new();
            for (frame, timestamp) in (&frames).into_iter().zip(&frames.timestamps_sec) {
                // The pass core's frame-encode primitive — the same helper
                // the layers vision pass uses over its published frame
                // assets: one encode per frame, no intermediate base64
                // data-URL round trip (T7 strangler-fig).
                match crate::gallery::vision::load_image_as_png_base64(
                    &frame.to_string_lossy(),
                )
                .await
                {
                    Ok(image) => {
                        image_b64s.push(image);
                        observed_timestamps.push(*timestamp);
                    }
                    Err(error) => {
                        frame_read_failures.push(format!("{}: {error}", frame.display()))
                    }
                }
            }
            if !frame_read_failures.is_empty() {
                tracing::warn!(
                    target: "hkask.mcp.media",
                    failure_count = frame_read_failures.len(),
                    causes = %frame_read_failures.join("; "),
                    "Some extracted keyframes could not be read"
                );
            }

            if image_b64s.is_empty() {
                return Err(McpToolError::internal(format!("No sampled frames readable: {}", frame_read_failures.join("; "))));
            }
            let coverage = sampled_coverage(interval_sec, max_frames, &observed_timestamps);
            let mut vars = HashMap::new();
            vars.insert("style", style_str);
            let prompt = self
                .render_prompt("video_caption", &vars)
                .map_err(|e| McpToolError::internal(format!("Template render failed: {}", e)))?;

            let prompt = format!("{prompt}\nDescribe ONLY the supplied sampled visual frames. Do not infer audio, speech, unseen events or whole-recording coverage. Source frame timestamps in image order (seconds): {observed_timestamps:?}. State the sampled-only limitation in the description.");
            // The pass-model chain (T7): the same resolution as the layers
            // vision pass — per-call override absent, then
            // HKASK_MEDIA_PASS_MODEL, then HKASK_MEDIA_VISION_MODEL — not
            // the analysis-only require_vision path.
            let vision_model = crate::layer_pass::LayerPassModelChain::Shared
                .resolve(None)
                .map_err(crate::tools::layers::map_layer_pass_error)?;
            let params = hkask_types::template::LLMParameters::default();
            let result = self
                .vision_port
                .generate_vision(&prompt, &image_b64s, &params, Some(vision_model.as_str()))
                .await;

            match result {
                Ok(r) => Ok(serde_json::json!({
                    "caption": r.text.trim(),
                    "style": style_str,
                    "frames_analyzed": image_b64s.len(),
                    "source": source.identity,
                    "sampling": coverage,
                    "frame_read_failures": frame_read_failures,
                })),
                Err(e) => Err(classify_inference_error("Vision inference failed", e)),
            }
        })
        .await
    }

    #[tool(
        description = "Sample original video frames as durable gallery assets with source hash identity and actual source PTS. Returns stable asset IDs, source mappings, and per-frame publication failures."
    )]
    pub async fn video_extract_frames(
        &self,
        Parameters(VideoExtractFramesRequest {
            video_url,
            interval_sec,
            max_frames,
        }): Parameters<VideoExtractFramesRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_extract_frames", async {
            let _admission = self.admit_heavy_operation()?;
            validate_sampling(interval_sec, max_frames)?;
            crate::admit_media_source(&video_url).await?;
            self.require_ffmpeg()?;

            let source = SourceSnapshot::capture(&self.gallery_store, &video_url).await?;
            require_video_stream(&self.ffmpeg, &video_url, &source.path(), "frame extraction")
                .await?;
            let frames = self
                .ffmpeg
                .extract_keyframes(&source.path(), interval_sec, max_frames)
                .await
                .map_err(map_media_error)?;

            if frames.is_empty() {
                return Err(McpToolError::failed_precondition(
                    "No keyframes extracted from video.",
                ));
            }

            // Only extracted scratch outputs are consumed by the atomic publisher.
            let mut imported = Vec::new();
            let mut failures = Vec::new();
            for (frame_index, (frame, timestamp)) in (&frames)
                .into_iter()
                .zip(&frames.timestamps_sec)
                .enumerate()
            {
                let mut params = source.identity.clone();
                params["source_pts_sec"] = serde_json::json!(timestamp);
                params["frame_index"] = serde_json::json!(frame_index);
                params["sampling_interval_sec"] = serde_json::json!(interval_sec);
                params["timestamp_basis"] =
                    serde_json::json!("selected_original_frame_showinfo_pts");
                let publication = image::image_dimensions(frame)
                    .map_err(|error| {
                        McpToolError::internal(format!("Invalid extracted image: {error}"))
                    })
                    .and_then(|_| {
                        crate::assets::publish_local_media(
                            &self.gallery_store,
                            frame,
                            "video_extract_frames",
                            "extracted",
                            crate::assets::LocalMediaFormat::Jpg,
                            &params,
                        )
                    });
                match publication {
                    Ok(result) => imported.push(result),
                    Err(error) => failures.push(serde_json::json!({
                        "frame_index": frame_index, "source_pts_sec": timestamp,
                        "source": source.identity, "cause": error.to_string(),
                    })),
                }
            }

            if !failures.is_empty() {
                tracing::warn!(
                    target: "hkask.mcp.media",
                    extracted = frames.len(),
                    imported = imported.len(),
                    failed = failures.len(),
                    "Some extracted keyframes could not be imported"
                );
            }
            let status = if failures.is_empty() {
                "completed"
            } else if imported.is_empty() {
                "failed"
            } else {
                "partial"
            };

            Ok(serde_json::json!({
                "status": status,
                "source": source.identity,
                "sampling": sampled_coverage(interval_sec, max_frames, &frames.timestamps_sec),
                "frames_extracted": frames.len(),
                "frames_imported": imported.len(),
                "frames": imported,
                "failures": failures,
            }))
        })
        .await
    }

    #[tool(
        description = "Probe a video file for metadata — duration, dimensions, codec, fps, bit rate. Uses ffprobe (bundled with ffmpeg)."
    )]
    pub async fn video_info(
        &self,
        Parameters(VideoInfoRequest { video_url }): Parameters<VideoInfoRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_info", async {
            let _admission = self.admit_heavy_operation()?;
            self.admit_local_media_inputs(std::slice::from_ref(&video_url))
                .await?;
            let ffmpeg = self.require_ffmpeg()?;
            let snapshot = capture_remote_ffmpeg_input(&self.gallery_store, &video_url).await?;
            let input_path = ffmpeg_input_path(&video_url, &snapshot);
            let info = ffmpeg.probe(&input_path).await.map_err(map_media_error)?;
            serde_json::to_value(&info)
                .map_err(|e| McpToolError::internal(format!("encode video info: {e}")))
        })
        .await
    }

    /// Download a video from a URL (YouTube, Vimeo, direct file, etc.) to
    /// local storage, index it in the gallery, and return a media block for
    /// immediate viewing. Uses `yt-dlp` for platform URLs. Complements the
    /// streaming widget (W1): stream for immediate viewing, fetch for
    /// persistence.
    #[tool(
        description = "Download a video from a URL (YouTube, Vimeo, direct file) through yt-dlp (required for platform URLs) to local storage, index it in the gallery, and return a media block for viewing. Each downloaded stream is refused above 4 GiB and the whole fetch is stopped at 600 s; both bounds are named in the refusal. URL validation is pre-flight; the yt-dlp child resolves independently, so a DNS-rebinding window remains."
    )]
    pub async fn video_fetch(
        &self,
        Parameters(VideoFetchRequest { url }): Parameters<VideoFetchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "video_fetch", async {
            let _admission = self.admit_heavy_operation()?;
            if url.trim().is_empty() {
                return Err(McpToolError::invalid_argument("url must not be empty"));
            }

            // Pre-flight only: this resolves and screens the URL in-process,
            // but yt-dlp performs its own DNS resolution and follows redirects
            // in a child process, so DNS-rebinding and redirect-scheme gaps
            // remain. The initial URL is nevertheless required to be HTTPS.
            let parsed_url = reqwest::Url::parse(url.trim()).map_err(|error| {
                McpToolError::invalid_argument(format!("video_fetch URL is invalid: {error}"))
            })?;
            if parsed_url.scheme() != "https" {
                return Err(McpToolError::invalid_argument(
                    "video_fetch requires an https URL",
                ));
            }
            validate_tool_url_with_dns(parsed_url.as_str()).await?;
            let ytdlp = self.require_yt_dlp()?;
            let scratch = tempfile::Builder::new()
                .prefix(".video-fetch-")
                .tempdir_in(crate::assets::generated_assets_dir())
                .map_err(|error| {
                    McpToolError::internal(format!("create video_fetch scratch directory: {error}"))
                })?;
            let output_path = scratch.path().join("download.mp4");

            let fetch = ytdlp
                .fetch(&url, &output_path)
                .await
                .map_err(map_media_error)?;
            let metadata = std::fs::metadata(&output_path).map_err(|error| {
                McpToolError::internal(format!(
                    "yt-dlp completed without a readable output file {}: {error}",
                    output_path.display()
                ))
            })?;
            if !metadata.is_file() || metadata.len() == 0 {
                let cleanup = std::fs::remove_file(&output_path);
                let detail = match cleanup {
                    Ok(()) => String::new(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                    Err(error) => format!("; cleanup failed: {error}"),
                };
                return Err(McpToolError::internal(format!(
                    "yt-dlp produced no complete media file{}",
                    detail
                )));
            }

            let mut result = crate::assets::publish_local_media(
                &self.gallery_store,
                &output_path,
                "video_fetch",
                "fetched",
                crate::assets::LocalMediaFormat::Mp4,
                &serde_json::json!({ "source_url": url }),
            )?;
            if let Some(warning) = fetch.warning
                && let Some(object) = result.as_object_mut()
            {
                object.insert("warning".to_string(), serde_json::Value::String(warning));
            }
            Ok(result)
        })
        .await
    }
}

#[cfg(test)]
mod curation_tests {
    use super::*;
    use sha2::Digest;

    struct NoProvider;
    crate::test_support::media_inference_stub! {
        NoProvider,
        generate(self, _prompt): {
            Box::pin(async { panic!("curation test must not call providers") })
        }
    }

    fn store() -> Arc<GalleryStore> {
        Arc::new(
            GalleryStore::from_driver(
                hkask_storage::database::sqlite::SqliteDriver::in_memory_driver(),
            )
            .expect("in-memory gallery"),
        )
    }

    fn server(store: Arc<GalleryStore>, ffmpeg: FfmpegRunner) -> MediaServer {
        MediaServer::new(
            hkask_types::WebID::new(),
            Arc::new(NoProvider),
            Arc::new(Mutex::new(None)),
            store,
            templates::create_env().expect("media templates"),
            ffmpeg,
            YtDlpRunner::detect(),
            jobs::new_job_store(),
            None,
            Default::default(),
        )
    }

    /// The local source is hashed by streaming and read in place: the
    /// snapshot's path IS the original, and no private copy is made
    /// (measured on the l2 frames-large row: a 1.1 GB copy cost 1676 ms;
    /// the streaming hash of the original costs ~116 ms).
    #[test]
    fn ffmpeg_input_path_prefers_the_snapshot_for_remote_sources() {
        let snapshot = SourceSnapshot {
            file: None,
            local_path: Some(std::path::PathBuf::from("/tmp/snapshot.mp4")),
            identity: serde_json::json!({}),
        };
        assert_eq!(
            ffmpeg_input_path("https://example.com/source.mp4", &Some(snapshot)),
            "/tmp/snapshot.mp4"
        );
        assert_eq!(
            ffmpeg_input_path("/local/source.mp4", &None),
            "/local/source.mp4"
        );
    }

    #[test]
    fn temp_path_guard_removes_artifacts_on_drop_and_honors_disarm() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("artifact.tmp");
        std::fs::write(&file, b"x").expect("write");
        drop(TempPathGuard::file(file.clone()));
        assert!(!file.exists(), "file guard removes on drop");

        let scratch = dir.path().join("scratch");
        std::fs::create_dir(&scratch).expect("mkdir");
        std::fs::write(scratch.join("part"), b"x").expect("write");
        drop(TempPathGuard::dir(scratch.clone()));
        assert!(!scratch.exists(), "dir guard removes recursively on drop");

        let kept = dir.path().join("kept.tmp");
        std::fs::write(&kept, b"x").expect("write");
        let mut guard = TempPathGuard::file(kept.clone());
        guard.disarm();
        drop(guard);
        assert!(kept.exists(), "disarmed guard leaves the artifact");
    }

    #[tokio::test]
    async fn local_capture_reads_the_original_in_place() {
        use sha2::Digest;

        let store = store();
        let dir = crate::test_support::contained_tempdir().expect("temp dir");
        let media = dir.path().join("source.mp4");
        std::fs::write(&media, b"local source bytes").expect("write source");
        let snapshot = SourceSnapshot::capture(&store, &media.to_string_lossy())
            .await
            .expect("capture");
        let mut hasher = sha2::Sha256::new();
        hasher.update(b"local source bytes");
        assert_eq!(
            snapshot.identity["source_sha256"],
            format!("{:x}", hasher.finalize())
        );
        assert_eq!(
            snapshot.path(),
            media
                .canonicalize()
                .expect("canonical")
                .to_string_lossy()
                .into_owned(),
            "the local source is read in place, not copied into a private snapshot"
        );
    }

    #[test]
    fn sampled_visual_coverage_distinguishes_plan_from_observation() {
        let coverage = sampled_coverage(2.0, 3, &[0.37, 2.42]);
        assert_eq!(coverage["requested"]["nominal_last_sample_offset_sec"], 4.0);
        assert_eq!(
            coverage["observed"]["source_pts_sec"],
            serde_json::json!([0.37, 2.42])
        );
        assert!(
            coverage["limitation"]
                .as_str()
                .expect("limitation")
                .contains("whole-recording coverage are not assessed")
        );
        assert!(validate_sampling(f32::NAN, 3).is_err());
        assert!(validate_sampling(2.0, 0).is_err());
        assert!(validate_sampling(2.0, 3).is_ok());
        let request: SampledVideoCaptionRequest = serde_json::from_value(serde_json::json!({
            "video_url": "source.mp4", "interval_sec": 7.5, "max_frames": 4,
        }))
        .expect("sampling controls deserialize");
        assert_eq!((request.interval_sec, request.max_frames), (7.5, 4));
    }

    #[tokio::test]
    async fn missing_source_is_not_found_before_processing() {
        let root = crate::test_support::contained_tempdir().expect("tempdir");
        let path = root.path().join("missing.mp4").display().to_string();
        let server = server(store(), FfmpegRunner::detect());
        let extract = server
            .video_extract_frames(Parameters(VideoExtractFramesRequest {
                video_url: path.clone(),
                interval_sec: 2.0,
                max_frames: 1,
            }))
            .await
            .expect_err("missing source must fail");
        assert!(extract.to_string().contains("not_found"));
        let caption = server
            .video_caption(Parameters(SampledVideoCaptionRequest {
                video_url: path,
                style: None,
                interval_sec: 2.0,
                max_frames: 1,
            }))
            .await
            .expect_err("caption missing source must fail");
        assert!(caption.to_string().contains("not_found"));
    }

    struct EnvironmentGuard(&'static str, Option<std::ffi::OsString>);
    impl EnvironmentGuard {
        fn set(key: &'static str, value: &std::ffi::OsStr) -> Self {
            let guard = Self(key, std::env::var_os(key));
            unsafe { std::env::set_var(key, value) };
            guard
        }
    }
    impl Drop for EnvironmentGuard {
        fn drop(&mut self) {
            match self.1.take() {
                Some(value) => unsafe { std::env::set_var(self.0, value) },
                None => unsafe { std::env::remove_var(self.0) },
            }
        }
    }

    struct SampledVision;
    crate::test_support::media_inference_stub! {
        SampledVision,
        generate(self, _prompt): {
            Box::pin(async { panic!("caption must use the visual port") })
        },
        generate_vision(self, prompt, images): {
            assert_eq!(images.len(), 1);
            assert!(prompt.contains("3.7"));
            assert!(prompt.contains("Do not infer audio, speech, unseen events or whole-recording coverage"));
            Box::pin(async { Ok(hkask_types::InferenceResult {
                text: "One sampled visual frame; unobserved events are not assessed.".into(),
                model: "mock".into(),
                usage: hkask_types::InferenceUsage { prompt_tokens: 1, completion_tokens: 1,
                    total_tokens: 2, reported: true },
                finish_reason: "stop".into(), tool_calls: Vec::new(), reasoning: None,
            }) })
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn caption_controls_and_sampled_limitations_roundtrip_without_provider()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let _model = EnvironmentGuard::set(
            crate::models::VISION_ENV,
            std::ffi::OsStr::new("mock/visual"),
        );
        let root = crate::test_support::contained_tempdir()?;
        // A real video: the tool probes the source before the (fake)
        // extractor runs.
        let source = root.path().join("original.mp4");
        crate::test_support::media_fixture(&source, &[]).await?;
        let source_bytes = std::fs::read(&source)?;
        let image = root.path().join("sample.jpg");
        image::RgbImage::new(2, 2).save(&image)?;
        let script = root.path().join("sample.sh");
        let fixture = image.to_string_lossy().replace('\'', "'\\''");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor arg do pattern=$arg; done\noutput=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/001/')\ncp '{fixture}' \"$output\"\nprintf '[Parsed_showinfo_1] n: 0 pts_time:3.7\\n' >&2\n"
            ),
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        let mut server = server(
            store(),
            FfmpegRunner::with_binary(script.display().to_string(), root.path().join("scratch")),
        );
        server.vision_port = Arc::new(SampledVision);
        let response = server
            .video_caption(Parameters(SampledVideoCaptionRequest {
                video_url: source.display().to_string(),
                style: None,
                interval_sec: 7.5,
                max_frames: 4,
            }))
            .await?;
        let envelope: serde_json::Value = serde_json::from_str(&response)?;
        let payload = &envelope["content"];
        assert_eq!(payload["frames_analyzed"], 1);
        assert_eq!(payload["sampling"]["requested"]["interval_sec"], 7.5);
        assert_eq!(payload["sampling"]["requested"]["max_frames"], 4);
        assert_eq!(
            payload["sampling"]["observed"]["source_pts_sec"],
            serde_json::json!([3.7])
        );
        assert!(
            payload["sampling"]["limitation"]
                .as_str()
                .ok_or("missing limitation")?
                .contains("Sampled visual frames only")
        );
        assert_eq!(std::fs::read(source)?, source_bytes);
        Ok(())
    }

    /// The tool must persist selected-frame PTS and the exact decoded source
    /// revision while retaining useful frames when a sibling is invalid.
    #[cfg(unix)]
    #[tokio::test]
    async fn extracted_frame_provenance_roundtrip_preserves_source_and_partial_failures()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::PermissionsExt;
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let root = crate::test_support::contained_tempdir()?;
        let _guard = EnvironmentGuard::set("HKASK_ARTIFACTS_DIR", root.path().as_os_str());
        // A real video: the tool probes the source before the (fake)
        // extractor runs.
        let original = root.path().join("original.mp4");
        crate::test_support::media_fixture(&original, &[]).await?;
        let original_bytes = std::fs::read(&original)?;
        let original_bytes = original_bytes.as_slice();
        let fixture = root.path().join("fixture.jpg");
        image::RgbImage::new(2, 2).save(&fixture)?;
        let script = root.path().join("extract.sh");
        let fixture_path = fixture.to_string_lossy().replace('\'', "'\\''");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nfor arg do pattern=$arg; done\nfirst=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/001/')\nsecond=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/002/')\ncp '{fixture_path}' \"$first\"\nprintf invalid > \"$second\"\nprintf '[Parsed_showinfo_1] n: 0 pts_time:0.37\\n[Parsed_showinfo_1] n: 1 pts_time:4.9\\n' >&2\n"
            ),
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        let store = store();
        let gallery = store.open(&root.path().display().to_string(), GalleryMode::ReadOnly)?;
        let hash = format!("{:x}", sha2::Sha256::digest(original_bytes));
        let parent = store.add_media(
            &gallery.id,
            &original.display().to_string(),
            &hash,
            0,
            0,
            "mp4",
            original_bytes.len() as u64,
            "video",
        )?;
        let scratch = root.path().join("scratch");
        let server = server(
            store.clone(),
            FfmpegRunner::with_binary(script.display().to_string(), scratch.clone()),
        );
        let response = server
            .video_extract_frames(Parameters(VideoExtractFramesRequest {
                video_url: original.display().to_string(),
                interval_sec: 2.0,
                max_frames: 2,
            }))
            .await?;
        let envelope: serde_json::Value = serde_json::from_str(&response)?;
        let payload = &envelope["content"];
        assert_eq!(payload["status"], "partial");
        assert_eq!(payload["frames_imported"], 1);
        assert_eq!(payload["failures"][0]["source_pts_sec"], 4.9);
        let frame = &payload["frames"][0];
        assert_eq!(frame["source_pts_sec"], 0.37);
        assert_eq!(frame["source_sha256"], hash);
        assert_eq!(frame["source_id"], format!("urn:sha256:{hash}"));
        let id = frame["gallery_asset_id"]
            .as_str()
            .ok_or("missing gallery asset id")?;
        let lineage = store.get_generation(id)?.ok_or("missing lineage")?;
        assert_eq!(lineage.parent_image_id.as_deref(), Some(parent.id.as_str()));
        let params: serde_json::Value =
            serde_json::from_str(lineage.params.as_deref().ok_or("missing params")?)?;
        assert_eq!(params["source_sha256"], hash);
        assert_eq!(params["source_pts_sec"], 0.37);
        assert!(store.get_omc_creation_graph(id)?.is_some());
        let durable = store.get_by_id(id)?;
        assert!(std::path::Path::new(&durable.absolute_path).is_file());
        drop(server);
        assert_eq!(std::fs::read(&original)?, original_bytes);
        assert!(std::path::Path::new(&durable.absolute_path).is_file());
        assert!(!scratch.exists());
        Ok(())
    }
}
