//! Types for hkask-mcp-media — MCP tool request input structs.
//!
//! All types implement `Deserialize + JsonSchema` for MCP tool input validation.
//! Transcript types (`TimedWord`/`TranscriptSegment`/`TranscriptBundle`) are
//! defined in this server's `transcript` module (`src/transcript.rs`) —
//! `hkask_types` carries no transcript types (verified by grep 2026-08-30).

use hkask_types::tool_schema::{optional_string_enum, optional_string_enum_list, string_enum};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ── Image description ────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DescribeImageRequest {
    /// A local image path (file:// accepted), an http(s) URL, or a
    /// data:<mime>;base64 URI.
    pub image_url: String,
    /// Caption style: "descriptive" (default), "artistic", "technical", "alt_text".
    #[serde(default)]
    #[schemars(schema_with = "optional_caption_style_schema")]
    pub style: Option<String>,
}

/// The closed vocabularies of the gallery tools. Each list is the single
/// source for its input schema's enumeration and for the handler's refusal.
pub const CAPTION_STYLES: [&str; 4] = ["descriptive", "artistic", "technical", "alt_text"];
pub const GALLERY_MODES: [&str; 3] = ["read-only", "copy-on-write", "destructive"];
pub const SEARCH_MODES: [&str; 2] = ["tags", "semantic"];
pub const ANALYZE_MODES: [&str; 3] = ["new", "all", "selection"];
pub const TIMELINE_PERIODS: [&str; 3] = ["year", "month", "decade"];
pub const FACE_STATUSES: [&str; 2] = ["valid", "rejected"];
pub const IMPORT_MEDIA_TYPES: [&str; 2] = ["video", "audio"];
pub use hkask_media::wire::GALLERY_ANNOTATION_KINDS as ANNOTATION_KINDS;
/// The closed vocabularies of the transcript tools, on the same terms.
pub use hkask_media::wire::{LOCATE_BASES, TRANSCRIPT_ANNOTATION_KINDS};
pub const SPEAKER_SOURCES: [&str; 2] = ["audio", "text"];
pub const TRANSCRIPT_SEARCH_MODES: [&str; 1] = ["lexical"];

fn optional_caption_style_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&CAPTION_STYLES)
}
fn gallery_mode_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&GALLERY_MODES)
}
fn optional_search_mode_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&SEARCH_MODES)
}
fn optional_tag_types_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum_list(&crate::tools::gallery::TAG_TYPES)
}
fn analyze_mode_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&ANALYZE_MODES)
}
fn optional_pipelines_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum_list(&crate::tools::gallery::ANALYSIS_PIPELINES)
}
fn optional_face_status_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&FACE_STATUSES)
}
fn timeline_period_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&TIMELINE_PERIODS)
}
fn collage_layout_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&crate::tools::processing::COLLAGE_LAYOUTS)
}
fn import_media_type_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&IMPORT_MEDIA_TYPES)
}
pub(crate) fn transcript_search_mode_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    string_enum(&TRANSCRIPT_SEARCH_MODES)
}
fn optional_speaker_source_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&SPEAKER_SOURCES)
}
fn optional_caption_position_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&crate::video::ffmpeg::CAPTION_POSITIONS)
}

pub(crate) use hkask_media::wire::json_text_or_value;

// ── Gallery request types ────────────────────────────────────────────────

/// The request of a tool that takes no arguments. A handler with no
/// parameter is served an open schema and anything sent to it is dropped;
/// this makes "no arguments" a contract the boundary enforces.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoArguments {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryOrganizeRequest {
    /// Absolute path to the gallery folder.
    pub path: String,
    /// Policy mode: "read-only" (default), "copy-on-write", or "destructive".
    /// A gallery keeps the mode it was first organized with; the response
    /// reports mode_preserved when the requested mode was not applied.
    #[serde(default = "default_mode")]
    #[schemars(schema_with = "gallery_mode_schema")]
    pub mode: String,
    /// Whether to scan subdirectories recursively (default: true).
    #[serde(default = "default_true")]
    pub recursive: bool,
    /// Whether to automatically run AI analysis on newly added images (default: false).
    /// Vision LLM calls incur cost and latency. Only use when you want immediate searchability.
    #[serde(default)]
    pub auto_analyze: bool,
}

fn default_mode() -> String {
    "read-only".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GallerySearchRequest {
    pub query: String,
    /// Search mode: "tags" (default — fuzzy match against researcher tags and
    /// notes and model suggestions; works without embeddings) or "semantic"
    /// (caption-embedding cosine similarity; requires gallery_analyze to have
    /// generated captions; one embedding call per captioned image).
    #[serde(default)]
    #[schemars(schema_with = "optional_search_mode_schema")]
    pub mode: Option<String>,
    /// Semantic mode only: find images similar to this gallery image (by its
    /// caption embedding) instead of the query text. Refused in tags mode.
    pub image_index: Option<usize>,
    /// Maximum results, 1 to 100 (default 10 in tags mode, 5 in semantic mode).
    pub limit: Option<usize>,
    /// Tags mode only: restrict matches to these tag types.
    #[serde(default)]
    #[schemars(schema_with = "optional_tag_types_schema")]
    pub tag_types: Option<Vec<String>>,
    /// Minimum similarity, 0.0 to 1.0 (default 0.3).
    pub min_similarity: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryAnalyzeRequest {
    /// Which images to analyze: "new" (untagged only), "all" (everything), or "selection" (specific indices).
    #[serde(default = "default_analyze_mode")]
    #[schemars(schema_with = "analyze_mode_schema")]
    pub mode: String,
    /// Specific image indices (only when mode="selection").
    pub image_indices: Option<Vec<usize>>,
    /// Which pipelines to run: "faces", "objects", "colors", "composition", "scene". Default: "objects", "colors", "composition", "scene"; faces require explicit selection.
    #[serde(default)]
    #[schemars(schema_with = "optional_pipelines_schema")]
    pub pipelines: Option<Vec<String>>,
    /// Maximum images to process (safety limit, default: 50).
    #[serde(default = "default_analyze_limit")]
    pub max_images: usize,
}

fn default_analyze_mode() -> String {
    "new".to_string()
}
fn default_analyze_limit() -> usize {
    50
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryRefreshRequest {
    /// Whether to scan subdirectories recursively (default: true).
    #[serde(default = "default_true")]
    pub recursive: bool,
    /// Whether to include face detection in the pipeline (default: false).
    /// Face tagging is a separate workflow — enable this only when you want to re-tag faces.
    #[serde(default)]
    pub include_faces: bool,
    /// Maximum images to process (safety limit, default: 50).
    #[serde(default = "default_analyze_limit")]
    pub max_images: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryNameFaceRequest {
    /// The image-local face index (from analyze results) within the named
    /// image. Face indices are per-image, not gallery-wide person groups.
    /// Required with `image_index`/`image_id`; optional when `face_tag_id`
    /// identifies the exact tag.
    pub face_group: Option<usize>,
    /// Stable gallery image index whose face is being named. Required unless
    /// `face_tag_id` is supplied.
    pub image_index: Option<usize>,
    /// Stable gallery image id whose face is being named. Alternative to
    /// `image_index`.
    pub image_id: Option<String>,
    /// Stable face tag id; names exactly that tag. Alternative to image
    /// identity plus `face_group`.
    pub face_tag_id: Option<String>,
    /// Overwrite a face tag that already carries a name. Default false:
    /// already-named faces are skipped.
    #[serde(default)]
    pub rename: bool,
    /// Legacy free-text name, retained so older callers deserialize. Naming
    /// is registry-anchored: this field is ignored and `face_id` is required.
    pub name: Option<String>,
    /// Face registry ID. Required; the person's name is resolved from the
    /// registry rather than accepted as free text.
    pub face_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaceValidateRequest {
    /// Gallery image index to validate as a face reference.
    pub image_index: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaceRegisterRequest {
    /// Gallery image index of the validated reference portrait.
    pub image_index: usize,
    /// Person's first name.
    pub first_name: String,
    /// Person's last name.
    pub last_name: String,
    /// Skip validation and register directly as valid (default: false).
    /// Use when you know the image is a good reference but validation is overly strict.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaceListRequest {
    /// Optional status filter: "valid" or "rejected".
    #[serde(default)]
    #[schemars(schema_with = "optional_face_status_schema")]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaceRemoveRequest {
    /// Face registry ID to remove.
    pub face_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FaceScanFolderRequest {
    /// Absolute path to the folder of reference face images. Each image must
    /// have a YAML sidecar (e.g. `alice.jpg.yaml`) with `first_name`,
    /// `last_name`, and optional `notes`. Defaults to `mcp/media/faces/`.
    pub folder_path: Option<String>,
    /// Skip validation and register each image directly as valid (default: false).
    /// Use when you know the image is a good reference but validation is overly strict.
    #[serde(default)]
    pub force: bool,
}

// ── Educt transcript-store requests ─────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductStoreTranscriptRequest {
    /// The full TranscriptBundle JSON exactly as returned by transcribe_bundle.
    #[serde(deserialize_with = "json_text_or_value")]
    pub transcript: hkask_types::AnyJsonValue,
    /// Optional gallery asset ID linking this transcript to a gallery asset
    /// (the asset JOIN for recall by asset).
    pub gallery_asset_id: Option<String>,
}

pub use hkask_media::wire::{
    EductDeleteTranscriptRequest, EductGetTranscriptRequest, EductListTranscriptsRequest,
};

pub use hkask_media::wire::EductStoreLayerRequest;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductListLayersRequest {
    pub transcript_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductParagraphPassRequest {
    pub transcript_id: String,
    /// Optional model override (provider-prefixed, e.g. "OpenRouter/…").
    /// Default: HKASK_MEDIA_PASS_MODEL, falling back to the media server's
    /// configured analysis model (HKASK_MEDIA_VISION_MODEL) — a chat-capable
    /// default. An explicit per-call override wins.
    pub model: Option<String>,
    /// Opt into the v2 structured-outputs mode (provider-enforced JSON
    /// Schema via chat_json). Default false — v1 (schema-in-prompt), the
    /// mode every catalog model serves.
    pub structured: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductSpeakerPassRequest {
    pub transcript_id: String,
    /// Optional model override (provider-prefixed, e.g. "OpenRouter/…").
    /// Default: HKASK_MEDIA_PASS_MODEL, falling back to the media server's
    /// configured analysis model (HKASK_MEDIA_VISION_MODEL) — a chat-capable
    /// default. An explicit per-call override wins.
    pub model: Option<String>,
    /// Speaker attribution source: "audio" (default — an audio-capable
    /// model hears the recording; the scaffold's primary source) or
    /// "text" (the text-cue pass — works with every model, approximate).
    #[serde(default)]
    #[schemars(schema_with = "optional_speaker_source_schema")]
    pub source: Option<String>,
    /// Opt into the v2 structured-outputs mode for the "text" source
    /// (provider-enforced JSON Schema). Not supported with source
    /// "audio" — the audio path is prompt-schema. Default false.
    pub structured: Option<bool>,
    /// Gated correction mode (plan §7 Phase 1b): instead of attributing
    /// from scratch, refine the latest stored speaker layer. The model
    /// proposes corrections to the current attribution and the
    /// deterministic locality gate accepts only contiguous changes of at
    /// most 5 words, reverting longer rewrites with a surfaced refusal.
    /// Requires source "text". Default false.
    pub correct_existing: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceEnrollRequest {
    pub transcript_id: String,
    /// Inclusive immutable source-word range authorizing one named speaker.
    pub start_word: usize,
    pub end_word: usize,
    pub speaker_name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceListRequest {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceRemoveRequest {
    pub profile_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoicePruneRequest {
    /// Delete profiles enrolled more than this many days ago. Maximum 365000.
    pub max_age_days: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VoiceIdentifyRequest {
    pub transcript_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductRetranscribeSectionRequest {
    pub transcript_id: String,
    /// Inclusive source word range to re-transcribe. Indices anchor the
    /// immutable source words, like every layer — working-view selections
    /// must be translated to source indices first (the reanchored index
    /// map).
    pub start_word: usize,
    pub end_word: usize,
    /// Optional ISO 639-1 language hint for the STT — same semantics as
    /// transcribe_bundle.
    pub language: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductCorrectionPassRequest {
    pub transcript_id: String,
    /// Optional model override (provider-prefixed, e.g. "OpenRouter/…").
    /// Default: HKASK_MEDIA_PASS_MODEL, falling back to the media server's
    /// configured analysis model (HKASK_MEDIA_VISION_MODEL) — a chat-capable
    /// default. An explicit per-call override wins.
    pub model: Option<String>,
    /// Opt into the v2 structured-outputs mode (provider-enforced JSON
    /// Schema via chat_json). Default false.
    pub structured: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductApplyCorrectionsRequest {
    pub transcript_id: String,
    /// Apply a specific correction layer by ID; defaults to the latest.
    pub layer_id: Option<String>,
}

pub use hkask_media::wire::EductRealignTranscriptRequest;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductHighlightPassRequest {
    pub transcript_id: String,
    /// The natural-language selection request (e.g. "where he explains
    /// the Cinderella curve") — resolved to word ranges with labels.
    pub request: String,
    /// Optional model override (provider-prefixed, e.g. "OpenRouter/…").
    /// Default: HKASK_MEDIA_PASS_MODEL, falling back to the media server's
    /// configured analysis model (HKASK_MEDIA_VISION_MODEL) — a chat-capable
    /// default. An explicit per-call override wins.
    pub model: Option<String>,
    /// Opt into the v2 structured-outputs mode (provider-enforced JSON
    /// Schema via chat_json). Default false.
    pub structured: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductEdlFromHighlightsRequest {
    pub transcript_id: String,
    /// Compose only highlights with this exact label; all highlights when
    /// omitted.
    pub label: Option<String>,
    /// Compose from a specific highlight layer by ID; defaults to the
    /// latest.
    pub layer_id: Option<String>,
}

pub use hkask_media::wire::{EductExportRequest, EductRenderEdlRequest};

pub use hkask_media::wire::EductLocateRequest;

/// Lifecycle status of a face registry entry, set at registration by the
/// validation result. Stored as TEXT in SQLite; the storage layer accepts
/// `&str` and this enum implements `AsRef<str>` for a typed call site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceStatus {
    Valid,
    Rejected,
}

impl std::fmt::Display for FaceStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_ref())
    }
}

impl AsRef<str> for FaceStatus {
    fn as_ref(&self) -> &str {
        match self {
            Self::Valid => "valid",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryTimelineRequest {
    /// Time period: "year" (default), "month", or "decade".
    #[serde(default = "default_period")]
    #[schemars(schema_with = "timeline_period_schema")]
    pub period: String,
    /// How many periods to include, newest first (default 5, 1 to 500).
    #[serde(default = "default_count")]
    pub count: usize,
    /// Max images per period (default 3, 1 to 500).
    #[serde(default = "default_per_period")]
    pub per_period: usize,
    /// Optional: keep only images with a tag containing one of these terms.
    pub search_terms: Option<Vec<String>>,
}

fn default_period() -> String {
    "year".to_string()
}
fn default_count() -> usize {
    5
}
fn default_per_period() -> usize {
    3
}

// ── Image editing request types ──────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCollageRequest {
    pub search_terms: Option<Vec<String>>,
    pub similar_to_index: Option<usize>,
    pub image_indices: Option<Vec<usize>>,
    /// Images taken by search_terms or similar_to_index, 1 to 9 (default 6).
    /// An explicit image_indices list is used whole.
    #[serde(default = "default_max_items")]
    pub max_items: usize,
    /// "grid" (default), "horizontal", "vertical" or "masonry".
    #[serde(default = "default_layout")]
    #[schemars(schema_with = "collage_layout_schema")]
    pub layout: String,
    #[serde(default = "default_spacing")]
    /// Gap between cells in pixels (default 8).
    pub spacing: u32,
    /// WIDTHxHEIGHT in pixels, each edge 1 to 8192 (default 1200x900).
    #[serde(default = "default_canvas")]
    pub canvas_size: String,
}

fn default_max_items() -> usize {
    6
}
fn default_layout() -> String {
    "grid".to_string()
}
fn default_spacing() -> u32 {
    8
}
fn default_canvas() -> String {
    "1200x900".to_string()
}

// ── Video request types ──────────────────────────────────────────────────

pub use hkask_media::wire::VideoClipRequest;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoToGifRequest {
    /// Local path or URL of the video.
    pub video_url: String,
    /// Where the GIF starts, in seconds (default 0).
    pub start_sec: Option<f32>,
    /// How long the GIF runs, in seconds (default 5).
    pub duration_sec: Option<f32>,
    /// Width in pixels, 1 to 8192 (default 480); height keeps the aspect ratio.
    pub width: Option<u32>,
    /// Frames per second, 1 to 100 (default 10).
    pub fps: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoAddCaptionRequest {
    /// Local path or URL of the video.
    pub video_url: String,
    /// The caption, drawn exactly as written.
    pub text: String,
    /// Where the caption sits: "top", "center" or "bottom" (default).
    #[serde(default)]
    #[schemars(schema_with = "optional_caption_position_schema")]
    pub position: Option<String>,
    /// Font size in pixels (default 24).
    pub font_size: Option<u32>,
}

pub use hkask_media::wire::VideoConcatRequest;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoExtractFramesRequest {
    /// URL of the video to extract frames from.
    pub video_url: String,
    /// Interval between frames in seconds (default 2.0).
    #[serde(default = "default_frame_interval")]
    pub interval_sec: f32,
    /// Maximum number of frames to extract (default 10).
    #[serde(default = "default_max_frames")]
    pub max_frames: u32,
}

fn default_frame_interval() -> f32 {
    2.0
}

fn default_max_frames() -> u32 {
    10
}

// ── Audio request types ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscribeBundleRequest {
    /// URL or local path of the audio/video to transcribe (local paths and
    /// file:// URIs naming existing files are read directly). An inline
    /// data: URI is not accepted.
    pub audio_url: String,
    /// Optional ISO 639-1 language code (e.g., "en", "ja").
    pub language: Option<String>,
    /// Optional provider-prefixed STT model override for this
    /// transcription — e.g. a configured cross-check model from
    /// `model_list` (transcript-reel Phase 1b). Default: the configured
    /// STT model; an explicit override makes the bounded cross-check
    /// restart-free (no settings change, no server restart).
    #[serde(default)]
    pub model: Option<String>,
    /// Optional stable gallery asset id of the RECORDING this
    /// transcription belongs to (R5, operator ruling 2026-10-28). The
    /// transcribe JOB stores and links the finished transcript to the
    /// recording on completion, so a panel-initiated transcription closes
    /// the loop end-to-end; the synchronous transcribe_bundle REFUSES it
    /// (storing belongs to transcribe_and_store) instead of silently
    /// dropping it.
    #[serde(default)]
    pub gallery_asset_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscribeAndStoreRequest {
    /// URL or local path of the audio/video to transcribe (local paths and
    /// file:// URIs naming existing files are read directly).
    pub audio_url: String,
    /// Optional ISO 639-1 language code (e.g., "en", "ja").
    pub language: Option<String>,
    /// Optional provider-prefixed STT model override for this
    /// transcription — e.g. a configured cross-check model from
    /// `model_list` (transcript-reel Phase 1b). Default: the configured
    /// STT model; an explicit override makes the bounded cross-check
    /// restart-free (no settings change, no server restart).
    pub model: Option<String>,
    /// Optional gallery asset id to key the transcript record to.
    pub gallery_asset_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioCaptureRequest {
    /// Duration to record in seconds (0.1 to 3600 = 1 hour).
    pub duration_secs: f32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordAndTranscribeRequest {
    /// Duration to record in seconds (0.1 to 3600 = 1 hour).
    pub duration_secs: f32,
    /// Optional ISO 639-1 language code for transcription.
    pub language: Option<String>,
}

// ── Historical lineage request types ─────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryLineageRequest {
    /// Index of the gallery image whose lineage to read.
    pub image_index: usize,
}

pub use hkask_media::wire::GalleryDeleteImageRequest;

// ── Model browser request types ─────────────────────────────────────────

/// Information about an available research media model.
/// Returned by `model_list` and `model_info` tools. Maps to the OMC `Participant`
/// concept — the model/provider is a participant in the creation task.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MediaModelInfo {
    /// Unique model identifier (the full prefixed name, e.g. "Provider/model").
    pub id: String,
    /// Human-readable model name without provider prefix.
    pub name: String,
    /// Provider name (e.g. "deepinfra", "openrouter").
    pub provider: String,
    /// Media modality: "audio" (speech-to-text) or "vision".
    pub modality: String,
    /// Supported research operations, such as transcription or visual analysis.
    pub capabilities: Vec<String>,
    /// Whether this is the configured default model for its modality.
    pub is_default: bool,
    /// Optional human-readable description.
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelListRequest {
    /// Optional provider filter (e.g. "deepinfra", "openrouter").
    /// If omitted, lists models from all providers.
    pub provider: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelInfoRequest {
    /// The model id to look up (the full prefixed name returned by `model_list`).
    pub model_id: String,
}

// ── Research job queue request types ──────────────────────────────────

pub use hkask_media::jobs_contract::{JOB_STATUSES, JobListPayload, JobRecord};
pub use hkask_media::wire::{JobCancelRequest, JobListRequest, JobSubmitRequest, RESEARCH_OPS};

/// Request to get the status of a specific job.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobStatusRequest {
    /// The job id (returned by `job_submit`).
    pub job_id: String,
}

// ── Media import request types ──────────────────────────────────────────

/// Request for gallery_add_media: import a video or audio file into the
/// gallery index (the former gallery_add_video / gallery_add_audio pair,
/// merged — the bodies differed only in media type and dimensions).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryAddMediaRequest {
    /// Absolute path to the media file.
    pub path: String,
    /// Media kind: "video" or "audio". Must match the file's streams.
    #[schemars(schema_with = "import_media_type_schema")]
    pub media_type: String,
    /// Video width in pixels (video only; read from the file when omitted).
    pub width: Option<u32>,
    /// Video height in pixels (video only; optional metadata).
    pub height: Option<u32>,
}

// ── Asset detail request types ──────────────────────────────────────────

pub use hkask_media::wire::{
    GalleryAnnotationCreateRequest, GalleryAnnotationDeleteRequest, GalleryAnnotationListRequest,
    GalleryAnnotationUpdateRequest, GalleryAssetDetailRequest, GalleryListAssetsRequest,
};

// ── Album request types ─────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryCreateAlbumRequest {
    /// Album name.
    pub name: String,
    /// Optional parent album ID for nested grouping.
    pub parent_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryMoveToAlbumRequest {
    /// Gallery image index to add to the album.
    pub image_index: usize,
    /// Album ID to add the image to.
    pub album_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryRemoveFromAlbumRequest {
    /// Gallery image index to remove from the album.
    pub image_index: usize,
    /// Album ID to remove the image from.
    pub album_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryDeleteAlbumRequest {
    /// Album ID to delete.
    pub album_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GalleryListAlbumMembersRequest {
    /// Album ID to list members for.
    pub album_id: String,
}

// ── Video info request types ────────────────────────────────────────────

/// Request to probe a video file for metadata (duration, dimensions, codec, fps).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoInfoRequest {
    /// URL or path of the video to probe.
    pub video_url: String,
}

// ── Audio editing request types ─────────────────────────────────────────

/// Request to trim an audio file to specified start/end times.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioTrimRequest {
    /// URL or path of the audio file to trim.
    pub audio_url: String,
    /// Start time in seconds.
    pub start_sec: f32,
    /// End time in seconds.
    pub end_sec: f32,
}

/// Request to concatenate multiple audio files into one.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AudioConcatRequest {
    /// List of audio file URLs or paths to concatenate, in order.
    pub audio_urls: Vec<String>,
}

// ── YouTube search and video fetch request types ────────────────────────

/// Request to search YouTube metadata through SerpApi.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct YoutubeSearchRequest {
    /// YouTube search query.
    pub query: String,
    /// Maximum number of video results to return (default 20, maximum 50).
    pub max_results: Option<u32>,
}

/// Request to download a video from a URL (YouTube, Vimeo, direct file, etc.)
/// to local storage and index it in the gallery.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VideoFetchRequest {
    /// URL of the video to download (YouTube, Vimeo, direct file URL, etc.).
    pub url: String,
}

/// Request to fetch one image over HTTPS from a public host into the
/// content-addressed image cache. Not the gallery: one-off reading
/// material never becomes a curated asset.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MediaFetchImageRequest {
    /// HTTPS URL of the image to fetch. Refused unless the scheme is
    /// `https`, the host is public, and the address carries no
    /// credentials.
    pub url: String,
}

// ── Media layer requests ──────────────────────────────────────────────

pub use hkask_media::wire::{
    LayersProvenanceRequest, LayersRenderRedactionsRequest, LayersStoreItemRequest,
    LayersStoreRequest, LayersTimeRangeRequest, LayersTranscriptRequest,
};
