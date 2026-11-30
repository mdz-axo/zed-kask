//! Shared MCP media wire contracts — tool-name inventory and request DTOs
//! shared between `hkask-mcp-media` and `media_panel` so the panel does not
//! link the server crate (`PRINCIPLES.md:P12.1`).
//!
//! `hkask-mcp-media`'s `tool_surface_tests` pins `MEDIA_TOOL_NAMES` against
//! its build-generated `TOOL_NAMES` and live rmcp router so a rename, addition,
//! or removal cannot silently drift.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The media MCP server id — matches `BUILT_IN_MCP_SERVERS` (`"media"`) and
/// `hkask_ipc_wire::media_wire::MEDIA_SERVER`.
pub const MEDIA_SERVER: &str = "media";

/// Canonical sorted list of every tool exposed by `hkask-mcp-media`.
/// Pinned against `hkask_mcp_media::TOOL_NAMES` in `hkask-mcp-media`'s tests.
pub const MEDIA_TOOL_NAMES: &[&str] = &[
    "audio_capture",
    "audio_concat",
    "audio_trim",
    "describe_image",
    "educt_annotation_create",
    "educt_annotation_delete",
    "educt_annotation_list",
    "educt_annotation_update",
    "educt_apply_corrections",
    "educt_correction_pass",
    "educt_delete_transcript",
    "educt_edl_from_highlights",
    "educt_export",
    "educt_get_transcript",
    "educt_highlight_pass",
    "educt_list_layers",
    "educt_list_transcripts",
    "educt_locate",
    "educt_paragraph_pass",
    "educt_realign_transcript",
    "educt_render_edl",
    "educt_retranscribe_section",
    "educt_search_transcripts",
    "educt_speaker_pass",
    "educt_store_layer",
    "educt_store_transcript",
    "face_list",
    "face_register",
    "face_remove",
    "face_scan_folder",
    "face_validate",
    "gallery_add_media",
    "gallery_analyze",
    "gallery_annotation_create",
    "gallery_annotation_delete",
    "gallery_annotation_list",
    "gallery_annotation_update",
    "gallery_asset_detail",
    "gallery_create_album",
    "gallery_delete_album",
    "gallery_delete_image",
    "gallery_lineage",
    "gallery_list_album_members",
    "gallery_list_albums",
    "gallery_list_assets",
    "gallery_move_to_album",
    "gallery_name_face",
    "gallery_organize",
    "gallery_refresh",
    "gallery_remove_from_album",
    "gallery_search",
    "gallery_status",
    "gallery_timeline",
    "image_create_collage",
    "job_cancel",
    "job_list",
    "job_status",
    "job_submit",
    "layers_audio_pass",
    "layers_edl_compose",
    "layers_export",
    "layers_get",
    "layers_list",
    "layers_render_edl",
    "layers_render_redactions",
    "layers_search",
    "layers_semantic_pass",
    "layers_shot_pass",
    "layers_stitch_tracks",
    "layers_store",
    "layers_transcript",
    "media_fetch_image",
    "model_info",
    "model_list",
    "record_and_transcribe",
    "transcribe_and_store",
    "transcribe_bundle",
    "video_add_caption",
    "video_caption",
    "video_clip",
    "video_concat",
    "video_extract_frames",
    "video_fetch",
    "video_info",
    "video_to_gif",
    "voice_enroll",
    "voice_identify",
    "voice_list",
    "voice_prune",
    "voice_remove",
    "youtube_search",
];

/// Closed vocabularies for transcript annotation kind and locate basis.
pub const TRANSCRIPT_ANNOTATION_KINDS: [&str; 2] = ["highlight", "strike"];
pub const LOCATE_BASES: [&str; 2] = ["working", "source"];

fn optional_string_enum(values: &[&str]) -> schemars::Schema {
    schemars::json_schema!({"anyOf": [{"type": "string", "enum": values}, {"type": "null"}]})
}

fn optional_transcript_annotation_kind_schema(
    _: &mut schemars::SchemaGenerator,
) -> schemars::Schema {
    optional_string_enum(&TRANSCRIPT_ANNOTATION_KINDS)
}

fn optional_locate_basis_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&LOCATE_BASES)
}

/// Deserialize an `AnyJsonValue` from either a JSON-encoded string or an inline JSON value.
pub fn json_text_or_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<hkask_types::AnyJsonValue, D::Error> {
    match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::String(text) => serde_json::from_str(&text)
            .map(hkask_types::AnyJsonValue)
            .map_err(|error| {
                serde::de::Error::custom(format!("expected complete JSON text: {error}"))
            }),
        value => Ok(hkask_types::AnyJsonValue(value)),
    }
}

/// The closed layer-kind vocabulary — what a layer asserts over its media.
/// Shot, semantic, object, ocr and audio_event layers are model-pass
/// products; researcher layers are human-authored annotations; edl layers
/// are composed edit decisions. The wire form is snake_case, matching the
/// stored `kind` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MediaLayerKind {
    Shot,
    Semantic,
    Object,
    Ocr,
    AudioEvent,
    Researcher,
    Edl,
}

impl MediaLayerKind {
    /// Every valid wire value, in declaration order — the closed set named
    /// in rejection messages.
    pub const VALID_VALUES: &'static [&'static str] = &[
        "shot",
        "semantic",
        "object",
        "ocr",
        "audio_event",
        "researcher",
        "edl",
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            MediaLayerKind::Shot => "shot",
            MediaLayerKind::Semantic => "semantic",
            MediaLayerKind::Object => "object",
            MediaLayerKind::Ocr => "ocr",
            MediaLayerKind::AudioEvent => "audio_event",
            MediaLayerKind::Researcher => "researcher",
            MediaLayerKind::Edl => "edl",
        }
    }

    /// Parse a stored `kind` column (or any wire value) into the enum.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "shot" => Some(MediaLayerKind::Shot),
            "semantic" => Some(MediaLayerKind::Semantic),
            "object" => Some(MediaLayerKind::Object),
            "ocr" => Some(MediaLayerKind::Ocr),
            "audio_event" => Some(MediaLayerKind::AudioEvent),
            "researcher" => Some(MediaLayerKind::Researcher),
            "edl" => Some(MediaLayerKind::Edl),
            _ => None,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductAnnotationCreateRequest {
    pub transcript_id: String,
    /// Inclusive immutable source-word indices, not corrected-text indices.
    pub start_word: usize,
    pub end_word: usize,
    pub label: String,
    pub note: String,
    /// Annotation kind: highlight (default — a labeled selection) or strike
    /// (an unannotated cut over the range; label and note must be blank).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "optional_transcript_annotation_kind_schema")]
    pub kind: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductAnnotationUpdateRequest {
    pub transcript_id: String,
    pub annotation_id: String,
    pub start_word: usize,
    pub end_word: usize,
    pub label: String,
    pub note: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductStoreLayerRequest {
    pub transcript_id: String,
    /// The layer as a tagged JSON object:
    /// {"kind": "speaker"|"paragraph"|"correction"|"highlight"|"edl"|"realignment", ...}.
    /// Validated against the transcript's word count before storage; a
    /// layer that fails validation is rejected with the named invariant.
    #[serde(deserialize_with = "json_text_or_value")]
    pub layer: hkask_types::AnyJsonValue,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductRealignTranscriptRequest {
    pub transcript_id: String,
    /// Re-anchor a specific correction layer by ID; defaults to the latest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EductLocateRequest {
    pub transcript_id: String,
    /// The passage to locate — quote the rendered form exactly (punctuation
    /// included). All word-aligned matches are returned with their time
    /// ranges; ambiguity is surfaced as all candidates, never a guess.
    pub text: String,
    /// The index basis of the returned ranges: `"working"` (the default —
    /// the timing-aligned working view the quote matched against) or
    /// `"source"` (immutable source-word indices, what correction-layer
    /// edits and other source-anchored layers require; converted through
    /// the re-anchored index map when a realignment is applied).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "optional_locate_basis_schema")]
    pub basis: Option<String>,
}

/// Provenance wire object for `layers_store`.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayersProvenanceRequest {
    /// The model that produced the layer (e.g. an inference-catalog label,
    /// or "user" for researcher-authored annotations).
    pub model: String,
    /// The prompt template that produced it (template name; for
    /// researcher-authored layers, a short description of the authoring path).
    pub prompt_template: String,
}

/// One item of a layer being stored — the wire form. `payload` is arbitrary
/// JSON in the `AnyJsonValue` JSON-text transport.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayersStoreItemRequest {
    /// Range start in source-PTS seconds.
    pub start_sec: f64,
    /// Range end in source-PTS seconds; omit for a point-in-time item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_sec: Option<f64>,
    /// The text a lexical search matches — must be nonblank.
    pub searchable_text: String,
    /// Arbitrary structured payload (labels, boxes, confidences, OCR text).
    #[serde(deserialize_with = "json_text_or_value")]
    pub payload: hkask_types::AnyJsonValue,
    /// Gallery asset ids of frames this item references; each must exist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_asset_ids: Option<Vec<String>>,
}

/// Request to store one media layer over a media file.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayersStoreRequest {
    /// Absolute local path (or URL) of the source media the layer annotates.
    pub media_path: String,
    /// Optional gallery asset ID linking the layer to a gallery asset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gallery_asset_id: Option<String>,
    /// Layer kind: "shot", "semantic", "object", "ocr", "audio_event",
    /// "researcher", or "edl" (closed set — unknown values are rejected
    /// naming the valid kinds).
    pub kind: MediaLayerKind,
    /// Optional human-readable label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Which model and prompt template produced the layer.
    pub provenance: LayersProvenanceRequest,
    /// The layer's items, keyed in source-PTS seconds and validated against
    /// the ffprobe-anchored media duration.
    pub items: Vec<LayersStoreItemRequest>,
}

/// Shared response DTO for `gallery_delete_image` acknowledgements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GalleryDeleteImageResponse {
    pub deleted: bool,
    pub image_id: String,
    pub file_deleted: bool,
    pub gallery_changed: bool,
    pub transcripts_detached: usize,
}

/// One researcher-supplied annotation row in `gallery_annotation_list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalleryAnnotationWireRow {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_id: Option<String>,
    pub tag_type: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_used: Option<String>,
    pub created_at: String,
}

/// Shared response DTO for `gallery_annotation_list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalleryAnnotationListResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gallery_asset_id: Option<String>,
    pub annotations: Vec<GalleryAnnotationWireRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
}

/// One transcript summary row in `educt_list_transcripts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSummaryWireRow {
    pub id: String,
    pub media_path: String,
    #[serde(default)]
    pub gallery_asset_id: Option<String>,
    #[serde(default)]
    pub source_gallery_asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_availability: Option<String>,
    #[serde(default)]
    pub detached_at: Option<String>,
    pub words_count: u64,
    pub has_word_timings: bool,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    pub audio_duration_secs: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub alignment: String,
}

/// Shared response DTO for `educt_list_transcripts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EductListTranscriptsResponse {
    pub count: u64,
    pub transcripts: Vec<TranscriptSummaryWireRow>,
}

/// One paragraph review flag block in a transcript `review` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptReviewBlockWire {
    pub start_word: usize,
    pub end_word: usize,
    #[serde(default)]
    pub min_confidence: Option<f64>,
    pub status: String,
}

/// Shared response DTO for the derived transcript `review` payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptReviewWire {
    pub threshold: f64,
    #[serde(default)]
    pub paragraph_layer_id: Option<String>,
    #[serde(default)]
    pub speaker_layer_id: Option<String>,
    pub blocks: Vec<TranscriptReviewBlockWire>,
    #[serde(default)]
    pub note: Option<String>,
}

/// Shared response DTO for `educt_export`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EductExportResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    pub output: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_params: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Format-specific effective parameter fields flattened onto the export
    /// response (e.g. `cues`, `rows`, `layer_ids`, `clips`).
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// One render-plan segment in a `layers_render_redactions` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RedactionRenderSegmentWire {
    pub mode: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub items: Vec<serde_json::Value>,
}

/// One applied redaction item in a `layers_render_redactions` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RedactionAppliedItemWire {
    pub item_id: String,
    pub effect: String,
    pub pixel_x: u32,
    pub pixel_y: u32,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub local_start_sec: f64,
    pub local_end_sec: f64,
    #[serde(default)]
    pub delogo_edge_inset: bool,
}

/// Shared response DTO for `layers_render_redactions`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayersRenderRedactionsResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    pub decision_layer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_path: Option<String>,
    pub decisions_rendered: usize,
    pub reencoded_segments: usize,
    pub stream_copied_segments: usize,
    pub segments: Vec<RedactionRenderSegmentWire>,
    pub applied_items: Vec<RedactionAppliedItemWire>,
}

/// Provenance header carried on each `layers_transcript` event row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualEventProvenanceWire {
    pub model: String,
}

/// One time-ordered event row in a `layers_transcript` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualEventWireRow {
    pub start_sec: f64,
    #[serde(default)]
    pub end_sec: Option<f64>,
    pub kind: String,
    pub layer_id: String,
    pub item_id: String,
    pub searchable_text: String,
    pub provenance: VisualEventProvenanceWire,
    pub evidence: Vec<String>,
    #[serde(default)]
    pub payload: Option<serde_json::Value>,
}

/// Shared response DTO for `layers_transcript`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayersTranscriptResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_id: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub events: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events_total: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub events_page: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds_present: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers_included: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_from: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_from: Option<Option<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_basis: Option<String>,
}

/// Summary header inside an `educt_get_transcript` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptGetSummaryWire {
    pub id: String,
    pub media_path: String,
    #[serde(default)]
    pub gallery_asset_id: Option<String>,
    #[serde(default)]
    pub source_gallery_asset_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_availability: Option<String>,
    #[serde(default)]
    pub detached_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words_count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_word_timings: Option<bool>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_duration_secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

/// One timed word in a working or source transcript bundle (pane-side
/// timing projection without STT confidence).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedWordWire {
    pub word: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Working transcript view inside an `educt_get_transcript` response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkingTranscriptWire {
    pub text: String,
    pub alignment: String,
    #[serde(default)]
    pub alignment_error: Option<String>,
    #[serde(default)]
    pub words: Option<Vec<crate::transcript::TimedWord>>,
    #[serde(default)]
    pub correction_layer_id: Option<String>,
    #[serde(default)]
    pub realignment_layer_id: Option<String>,
}

/// Immutable source transcript bundle slice consumed from `educt_get_transcript`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceTranscriptBundleWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_duration_secs: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_text: Option<String>,
    #[serde(default)]
    pub words: Option<Vec<crate::transcript::TimedWord>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<Vec<crate::transcript::TranscriptSegment>>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

/// Stored transcript layer envelope inside `educt_get_transcript.layers`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptLayerRecordWire {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_id: Option<String>,
    pub created_at: String,
    pub layer: serde_json::Value,
}

/// Shared response DTO for `educt_get_transcript` (default `include_words = true`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EductGetTranscriptResponse {
    pub summary: TranscriptGetSummaryWire,
    pub working_transcript: WorkingTranscriptWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<TranscriptLayerRecordWire>>,
    #[serde(default)]
    pub transcript: Option<SourceTranscriptBundleWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<TranscriptReviewWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<Vec<serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renders: Option<Vec<serde_json::Value>>,
}

/// Shared response DTO for `educt_get_transcript` when `include_words = false` (MD-30).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EductGetTranscriptCompactResponse {
    pub summary: TranscriptGetSummaryWire,
    pub full_text: String,
    pub working_text: String,
    pub words_count: usize,
    pub words_omitted: bool,
    pub review: TranscriptReviewWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers: Option<Vec<TranscriptLayerRecordWire>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<Vec<serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renders: Option<Vec<serde_json::Value>>,
}

/// Provenance header carried on transcript layers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerProvenanceWire {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub prompt_template: Option<String>,
}

impl LayerProvenanceWire {
    /// Mirrors the server's researcher-annotation identity guard.
    pub fn is_researcher_annotation(&self) -> bool {
        self.model.as_deref() == Some(crate::transcript_layers::RESEARCHER_ANNOTATION_MODEL)
            && self.prompt_template.as_deref()
                == Some(crate::transcript_layers::RESEARCHER_ANNOTATION_TEMPLATE)
    }
}

/// One highlight entry inside a `kind="highlight"` transcript layer.
pub type HighlightEntryWire = crate::transcript_layers::HighlightEntry;

/// Payload of a `kind="highlight"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightLayerWire {
    #[serde(default)]
    pub provenance: Option<LayerProvenanceWire>,
    pub highlights: Vec<HighlightEntryWire>,
}

/// Inclusive word range inside an EDL op.
pub type WordRangeWire = crate::transcript_select::WordRange;

/// One op inside a `kind="edl"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdlOpWire {
    pub op: String,
    #[serde(default)]
    pub range: Option<WordRangeWire>,
}

/// Payload of a `kind="edl"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdlLayerWire {
    #[serde(default)]
    pub provenance: Option<LayerProvenanceWire>,
    pub ops: Vec<EdlOpWire>,
}

/// Payload of a `kind="paragraph"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParagraphLayerWire {
    pub breaks_after: Vec<usize>,
}

/// One speaker span inside a `kind="speaker"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerSpanWire {
    pub start_word: usize,
    pub end_word: usize,
    pub speaker: String,
}

/// Payload of a `kind="speaker"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeakerLayerWire {
    pub spans: Vec<SpeakerSpanWire>,
}

/// One edit inside a `kind="correction"` transcript layer.
pub type CorrectionEditWire = crate::transcript_layers::CorrectionEdit;

/// Payload of a `kind="correction"` transcript layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionLayerWire {
    pub edits: Vec<CorrectionEditWire>,
}
