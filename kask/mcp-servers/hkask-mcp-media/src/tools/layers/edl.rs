//! The edl family: layers_render_redactions (tier-1 cover effects behind
//! the human-approved decision gate).

use super::*;

/// The hard human gate (design §6): no redaction renders without an
/// approved researcher-authored decision layer. Every rejection names the
/// layer — unknown, wrong-kind, machine-authored, other-recording, and
/// empty layers each fail here before any ffmpeg work starts.
fn load_redaction_decision_layer(
    driver: &dyn DatabaseDriver,
    layer_id: &str,
    media_path: &str,
) -> Result<MediaLayerRecord, McpToolError> {
    let Some(record) = layer_store::get_layer(driver, layer_id).map_err(map_layer_store_error)?
    else {
        return Err(McpToolError::not_found(format!(
            "redaction decision layer {layer_id} not found"
        )));
    };
    if record.kind != MediaLayerKind::Researcher {
        return Err(McpToolError::invalid_argument(format!(
            "layer {layer_id} must be a researcher-authored redaction decision \
             layer, got kind {}",
            record.kind.as_str()
        )));
    }
    if record.provenance.model != redaction::RESEARCHER_MODEL {
        return Err(McpToolError::failed_precondition(format!(
            "redaction decision layer {layer_id} was authored by model \
             \"{}\" — redaction decisions are human acts (provenance \
             model \"user\"), never machine-authored",
            record.provenance.model
        )));
    }
    // The same mistake as the other layer tools' other-recording refusal,
    // and the same kind (the layer exists; the caller paired it with the
    // wrong recording).
    if record.media_path != media_path {
        return Err(McpToolError::invalid_argument(format!(
            "redaction decision layer {layer_id} is not a decision layer for {media_path} \
             (it annotates {})",
            record.media_path
        )));
    }
    if record.items.is_empty() {
        return Err(McpToolError::not_found(format!(
            "redaction decision layer {layer_id} is empty — nothing to render"
        )));
    }
    Ok(record)
}

/// Parse the decision layer's items into renderable tier-1 decisions —
/// the per-item gate: a non-decision item fails as failed_precondition,
/// and a reserved tier-2 mask_track target fails as permission_denied
/// naming the serving path (the missing-credential contract; the
/// `NotConfigured` precedent at the pass error mapper).
fn parse_approved_decisions(
    record: &MediaLayerRecord,
    duration_secs: f64,
) -> Result<Vec<RedactionDecision>, McpToolError> {
    let mut decisions = Vec::with_capacity(record.items.len());
    for item in &record.items {
        match redaction::parse_decision(&record.id, item, duration_secs) {
            Ok(decision) => decisions.push(decision),
            Err(RedactionDecisionError::NotARedactionDecision(reason)) => {
                return Err(McpToolError::failed_precondition(reason));
            }
            Err(RedactionDecisionError::Tier2NotConfigured) => {
                // Reserved tier-2 vocabulary: permission_denied naming
                // the serving path (the postponed SAM-3 mask → removal
                // pipeline, model report R3).
                return Err(McpToolError::permission_denied(format!(
                    "redaction decision layer {} item {} targets kind \
                     mask_track — reserved tier-2 vocabulary \
                     (representable now, renderable once tier 2 exists); \
                     no mask/removal provider is configured on the \
                     tier-2 serving path (the postponed SAM-3 mask → \
                     removal pipeline, model report R3); tier-1 renders \
                     cover box targets only",
                    record.id, item.id
                )));
            }
        }
    }
    Ok(decisions)
}

/// Split the source into stream-copied parts at the plan's keyframe-aligned
/// boundaries — one seek-free segment-muxer split produces every copy part;
/// the parts tile the source exactly (a `-ss`/`-to` copy cannot — its video
/// read overshoots by the reorder depth and its audio seek lands whole
/// frames off). The parts map 1:1 onto the plan segments in time order;
/// the re-encoding segments' parts are discarded in favor of the filtered
/// renders. Empty when the plan has no stream-copy segment.
async fn split_stream_copy_parts(
    ffmpeg: &crate::video::ffmpeg::FfmpegRunner,
    media_path: &str,
    plan: &[redaction::PlanSegment],
    intermediates: &mut crate::assets::ScratchIntermediates,
) -> Result<Vec<std::path::PathBuf>, McpToolError> {
    if !plan
        .iter()
        .any(|segment| segment.mode == SegmentMode::StreamCopy)
    {
        return Ok(Vec::new());
    }
    let boundaries: Vec<f64> = plan
        .iter()
        .skip(1)
        .map(|segment| segment.start_sec)
        .collect();
    let parts = ffmpeg
        .segment_split(media_path, &boundaries)
        .await
        .map_err(map_media_error)?;
    if parts.len() != plan.len() {
        return Err(McpToolError::failed_precondition(format!(
            "the segment split produced {} parts for a {}-segment plan \
             — the keyframe boundaries diverged; refusing to render a \
             misaligned timeline",
            parts.len(),
            plan.len()
        )));
    }
    for part in &parts {
        intermediates.track(part.clone());
    }
    Ok(parts)
}

#[tool_router(router = layers_edl_router, vis = "pub")]
impl MediaServer {
    #[tool(
        description = "Render approved redaction decisions over one recording into a durable playable gallery asset — tier 1 (cover: blur, pixelate, black, delogo) of the visual-event-tagging design §6. Takes a media_path and the REQUIRED layer_id of a researcher-authored redaction decision layer (provenance model \"user\") whose items carry the vocabulary {op: redact, status: approved, effect: blur|pixelate|black|delogo, target: {kind: box, box: {x,y,w,h} in 0..1}}. No redaction renders without an approved decision layer — the hard human gate: unknown layers fail as not_found, wrong-kind/unapproved/malformed items as failed_precondition, a layer over another recording or a source without a video stream as invalid_argument, and machine-authored layers never render; every failure names the layer. Only the affected segments re-encode through the ffmpeg filter graph (time-ranged per item via enable=between over its range, spatial over the normalized box scaled to the probed frame dimensions), keyed to keyframe-aligned segment boundaries so the output timeline tiles the source exactly; untouched segments stream-copy. Source media bytes are never modified — the render publishes a new gallery asset with lineage. A mask_track target is reserved tier-2 vocabulary (representable now, renderable once tier 2 exists); requesting it fails as permission_denied naming the mask/removal serving path."
    )]
    pub async fn layers_render_redactions(
        &self,
        Parameters(request): Parameters<LayersRenderRedactionsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "layers_render_redactions", async {
            let _admission = self.admit_heavy_operation()?;
            crate::admit_media_source(&request.media_path).await?;
            let ffmpeg = self.require_ffmpeg()?;
            // ffmpeg's protocol whitelist is file,pipe: a remote recording
            // is captured to a private local snapshot before probing and
            // rendering. Layer lookup keeps the caller's source identity.
            let snapshot = crate::tools::processing::capture_remote_ffmpeg_input(
                &self.gallery_store,
                &request.media_path,
            )
            .await?;
            let input_path =
                crate::tools::processing::ffmpeg_input_path(&request.media_path, &snapshot);
            let probe = ffmpeg.probe(&input_path).await.map_err(map_media_error)?;
            if !probe.has_video_stream {
                return Err(McpToolError::invalid_argument(format!(
                    "redaction render requires a video stream; {} has none",
                    request.media_path
                )));
            }
            let driver = &**self.gallery_store.driver();
            let record =
                load_redaction_decision_layer(driver, &request.layer_id, &request.media_path)?;
            let duration_secs = probe.duration_secs as f64;
            let decisions = parse_approved_decisions(&record, duration_secs)?;
            // Re-encoded segments keep the source's codec family so the
            // concat demuxer's uniform-stream contract holds; an unmapped
            // codec is a visible degradation, never a silent mixed-codec
            // concat.
            let encoder_args = redaction::tier1_encoder_args(&probe.codec).ok_or_else(|| {
                McpToolError::failed_precondition(format!(
                    "tier-1 redaction render re-encodes affected segments in the \
                     source's codec family; source {} is {} — extend the tier-1 \
                     encoder map before redacting this recording",
                    request.media_path, probe.codec
                ))
            })?;
            let keyframe_times = ffmpeg
                .video_keyframe_times(&input_path)
                .await
                .map_err(map_media_error)?;
            let plan = redaction::build_segment_plan(&decisions, duration_secs, &keyframe_times);
            let mut intermediates =
                crate::assets::ScratchIntermediates::new("layers_render_redactions");
            let split_parts =
                split_stream_copy_parts(ffmpeg, &input_path, &plan, &mut intermediates).await?;
            let mut segment_paths: Vec<std::path::PathBuf> = Vec::with_capacity(plan.len());
            let mut applied_items = Vec::new();
            for (index, segment) in plan.iter().enumerate() {
                let path = match segment.mode {
                    SegmentMode::StreamCopy => {
                        split_parts.get(index).cloned().ok_or_else(|| {
                            McpToolError::internal(
                                "the segment split is missing a planned copy part",
                            )
                        })?
                    }
                    SegmentMode::Reencode => {
                        let in_segment: Vec<&RedactionDecision> = decisions
                            .iter()
                            .filter(|decision| segment.item_ids.contains(&decision.item_id))
                            .collect();
                        let (graph, applied) = redaction::build_filter_graph(
                            &in_segment,
                            segment.start_sec,
                            probe.width,
                            probe.height,
                        )
                        .map_err(|error| match error {
                            RedactionDecisionError::NotARedactionDecision(reason) => {
                                McpToolError::failed_precondition(reason)
                            }
                            // Unreachable in practice — parse_decision rejects
                            // mask_track targets before graph build — but the
                            // per-variant classification stays explicit.
                            RedactionDecisionError::Tier2NotConfigured => {
                                McpToolError::permission_denied(
                                    "mask_track target in a re-encode segment — \
                                     reserved tier-2 vocabulary; tier-1 renders \
                                     cover box targets only",
                                )
                            }
                        })?;
                        applied_items.extend(applied);
                        let rendered = ffmpeg
                            .clip_filtered(
                                &input_path,
                                segment.start_sec as f32,
                                segment.end_sec as f32,
                                &graph,
                                encoder_args,
                            )
                            .await
                            .map_err(map_media_error)?;
                        intermediates.track(rendered.clone());
                        rendered
                    }
                };
                segment_paths.push(path);
            }
            let output = if segment_paths.len() == 1 {
                segment_paths.first().cloned().ok_or_else(|| {
                    McpToolError::internal(
                        "redaction render produced no segment after a non-empty plan",
                    )
                })?
            } else {
                let segment_sources = segment_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>();
                ffmpeg
                    .concat(&segment_sources)
                    .await
                    .map_err(map_media_error)?
            };
            let segments_wire: Vec<hkask_media::wire::RedactionRenderSegmentWire> = plan
                .iter()
                .map(|segment| hkask_media::wire::RedactionRenderSegmentWire {
                    mode: segment.mode.as_str().to_string(),
                    start_sec: segment.start_sec,
                    end_sec: segment.end_sec,
                    items: segment
                        .item_ids
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                })
                .collect();
            let reencoded_segments = plan
                .iter()
                .filter(|segment| segment.mode == SegmentMode::Reencode)
                .count();
            let stream_copied_segments = plan.len() - reencoded_segments;
            let effective_params = serde_json::json!({
                "media_path": &request.media_path,
                "source": &request.media_path,
                "decision_layer_id": &record.id,
                "segments": &segments_wire,
                "decisions_rendered": decisions.len(),
                "reencoded_segments": reencoded_segments,
                "stream_copied_segments": stream_copied_segments,
            });
            let result = crate::assets::publish_local_media(
                &self.gallery_store,
                &output,
                "layers_render_redactions",
                "rendered",
                crate::assets::LocalMediaFormat::Mp4,
                &effective_params,
            )?;
            intermediates.cleanup().map_err(map_media_error)?;
            let applied_wire: Vec<hkask_media::wire::RedactionAppliedItemWire> = applied_items
                .into_iter()
                .map(|item| hkask_media::wire::RedactionAppliedItemWire {
                    item_id: item.item_id,
                    effect: item.effect.to_string(),
                    pixel_x: item.pixel_x,
                    pixel_y: item.pixel_y,
                    pixel_w: item.pixel_w,
                    pixel_h: item.pixel_h,
                    local_start_sec: item.local_start_sec,
                    local_end_sec: item.local_end_sec,
                    delogo_edge_inset: item.delogo_edge_inset,
                })
                .collect();
            let response = hkask_media::wire::LayersRenderRedactionsResponse {
                status: "rendered".to_string(),
                result: Some(result),
                decision_layer_id: record.id,
                media_path: Some(request.media_path),
                decisions_rendered: decisions.len(),
                reencoded_segments,
                stream_copied_segments,
                segments: segments_wire,
                applied_items: applied_wire,
            };
            serde_json::to_value(response).map_err(|error| {
                McpToolError::internal(format!("serialize layers_render_redactions: {error}"))
            })
        })
        .await
    }
}
