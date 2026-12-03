//! Media layer tools — store and recall time-keyed annotation layers over
//! stored video/audio recordings.
//!
//! Tool index:
//!
//! | Tool | Concern |
//! |------|---------|
//! | `layers_store` | Store a layer with validated items |
//! | `layers_transcript` | Read one recording's stored layers as one time-ordered event surface |
//! | `layers_render_redactions` | Render tier-1 redactions (blur/pixelate/black/delogo) |
//!
//! The media sibling of the educt transcript-store tools: transcripts anchor
//! layers to word indices, media layers anchor to source-PTS second ranges
//! over an immutable media file, with provenance following the same
//! interaction model. The store validates before persisting; a failing
//! layer is rejected with the named invariant and nothing is written.
//! Layers are database rows — these tools never modify source media bytes.

pub(crate) use crate::admit_media_source;
pub(crate) use crate::layer_pass::LayerPassError;
pub(crate) use crate::layer_store::{
    self, LayerProvenance, MediaLayerItem, MediaLayerKind, MediaLayerRecord, NewMediaLayer,
};
pub(crate) use crate::redaction::{self, RedactionDecision, RedactionDecisionError, SegmentMode};
pub(crate) use crate::tools::educt::{map_store_error, parse_json_value};
pub(crate) use crate::transcript_store::{self, TranscriptFilter};
pub(crate) use crate::types::{
    LayersRenderRedactionsRequest, LayersStoreItemRequest, LayersStoreRequest,
    LayersTranscriptRequest,
};
pub(crate) use hkask_storage::database::driver::DatabaseDriver;

use crate::*;

mod edl;
mod store;

/// Map the shared layer-pass error vocabulary for `tools::processing`,
/// which runs the same bounded passes outside the retired layers tools.
pub(crate) fn map_layer_pass_error(error: LayerPassError) -> McpToolError {
    match error {
        LayerPassError::UnparseableOutput { expected, raw } => {
            McpToolError::unavailable(format!("model output failed to parse as {expected}: {raw}"))
        }
        LayerPassError::Validation(validation) => {
            McpToolError::invalid_argument(format!("layer rejected: {validation}"))
        }
        LayerPassError::Prompt(message) => {
            McpToolError::internal(format!("prompt construction: {message}"))
        }
        LayerPassError::Inference(error) => {
            classify_inference_error("media layer pass failed", error)
        }
        LayerPassError::NotConfigured { kind, env } => McpToolError::permission_denied(format!(
            "no {kind} model configured — set {env} or pass an explicit model; \
             kask never falls back to a hidden code constant"
        )),
        LayerPassError::ChunkPlan(message) => {
            McpToolError::invalid_argument(format!("invalid chunk plan: {message}"))
        }
    }
}

/// Map store errors to MCP wire-level kinds per-variant (never a blanket
/// internal): a validation failure is InvalidArgument carrying the named
/// invariant; a missing gallery asset is NotFound; a DB failure is Internal.
pub(crate) fn map_layer_store_error(error: layer_store::LayerStoreError) -> McpToolError {
    match error {
        layer_store::LayerStoreError::Validation(validation) => {
            McpToolError::invalid_argument(format!("layer rejected: {validation}"))
        }
        layer_store::LayerStoreError::GalleryAssetNotFound { gallery_asset_id } => {
            McpToolError::not_found(format!("gallery asset {gallery_asset_id} not found"))
        }
        layer_store::LayerStoreError::Serialization(message) => McpToolError::internal(message),
        layer_store::LayerStoreError::Db(db) => {
            McpToolError::internal(format!("media layer store: {db}"))
        }
    }
}
