use super::*;

#[tool_router(router = educt_passes_router, vis = "pub")]
impl MediaServer {
    #[tool(
        description = "Run the paragraph pass over a stored transcript: an LLM identifies paragraph boundaries as word indices (never timestamps — the deterministic layer maps indices to time). The output is validated against the transcript's word count and stored as a provenance-carrying ParagraphLayer. The response carries pass stats (attempts/rejections/rejection_rate) — the measured v1 failure rate."
    )]
    pub async fn educt_paragraph_pass(
        &self,
        Parameters(EductParagraphPassRequest {
            transcript_id,
            model,
            structured,
        }): Parameters<EductParagraphPassRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_paragraph_pass", async {
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; the paragraph pass cannot \
                 anchor (NoWordTimings) — store a transcript from transcribe_bundle \
                 first",
            )?;
            let mode = if structured.unwrap_or(false) {
                PassMode::Structured
            } else {
                PassMode::PromptSchema
            };
            let layer = transcript_pass::run_paragraph_pass(
                &self.vision_port,
                &self.template_env,
                &bundle,
                mode,
                model.as_deref(),
            )
            .await
            .map_err(map_pass_error)?;
            let record = transcript_store::store_layer(
                driver,
                &transcript_id,
                &TranscriptLayer::Paragraph(layer),
            )
            .map_err(map_store_error)?;
            Ok(serde_json::json!({
                "stored": record,
                "pass_stats": transcript_pass::paragraph_pass_stats(),
            }))
        })
        .await
    }

    #[tool(
        description = "Run the speaker pass over a stored transcript. Source \"audio\" (default): an audio-capable model hears the recording and attributes speaker turns as word-index spans — the primary source. Source \"text\": the text-cue pass (works with every model, approximate). Both produce the same validated SpeakerLayer; provenance records which source produced it. correct_existing=true (with source \"text\") runs the gated correction pass instead: it refines the latest stored speaker layer — the locality gate accepts only contiguous changes of at most 5 words and reverts longer rewrites with a surfaced refusal. The response carries pass stats."
    )]
    pub async fn educt_speaker_pass(
        &self,
        Parameters(EductSpeakerPassRequest {
            transcript_id,
            model,
            source,
            structured,
            correct_existing,
        }): Parameters<EductSpeakerPassRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_speaker_pass", async {
            let source = source.as_deref().unwrap_or("audio");
            crate::tools::gallery::require_one_of(
                "source",
                source,
                &crate::types::SPEAKER_SOURCES,
            )?;
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; the speaker pass cannot \
                 anchor (NoWordTimings) — store a transcript from transcribe_bundle \
                 first",
            )?;
            // Structured outputs apply to the text passes only — the
            // audio path is prompt-schema (rejected here, never a silent
            // no-op).
            let structured_requested = structured.unwrap_or(false);
            if structured_requested && source != "text" {
                return Err(McpToolError::invalid_argument(
                    "structured outputs apply to the text passes (source \"text\"); the \
                     audio path is prompt-schema",
                ));
            }
            let mode = if structured_requested {
                PassMode::Structured
            } else {
                PassMode::PromptSchema
            };
            // Gated correction mode (plan §7 Phase 1b): refine the latest
            // stored speaker layer instead of attributing from scratch.
            // The locality gate decides what lands — the model only
            // proposes; long rewrites revert with a surfaced refusal.
            if correct_existing.unwrap_or(false) {
                if source != "text" {
                    return Err(McpToolError::invalid_argument(
                        "speaker correction mode (correct_existing=true) requires \
                         source \"text\" — it is the lexical post-pass; run the \
                         audio or text pass without correct_existing to attribute \
                         from scratch",
                    ));
                }
                let layers = transcript_store::list_layers(driver, &transcript_id)
                    .map_err(map_store_error)?;
                let Some(existing) = layers.iter().rev().find_map(|record| match &record.layer {
                    TranscriptLayer::Speaker(layer) => Some(layer),
                    _ => None,
                }) else {
                    return Err(McpToolError::not_found(format!(
                        "no speaker layer found for transcript {transcript_id} — the \
                         correction pass refines an existing attribution; run \
                         educt_speaker_pass first"
                    )));
                };
                let proposed = transcript_pass::run_speaker_correction_pass(
                    &self.vision_port,
                    &self.template_env,
                    &bundle,
                    existing,
                    mode,
                    model.as_deref(),
                )
                .await
                .map_err(map_pass_error)?;
                let (gated_spans, gate) = transcript_pass::gate_speaker_corrections(
                    bundle.words.len(),
                    &existing.spans,
                    &proposed.spans,
                );
                let gated = crate::transcript_layers::SpeakerLayer {
                    provenance: proposed.provenance,
                    spans: gated_spans,
                };
                let record = transcript_store::store_layer(
                    driver,
                    &transcript_id,
                    &TranscriptLayer::Speaker(gated),
                )
                .map_err(map_store_error)?;
                let mut result = serde_json::json!({
                    "stored": record,
                    "gate": gate,
                    "pass_stats": transcript_pass::speaker_correction_pass_stats(),
                });
                if let Some(note) = gate.reverted_note() {
                    result["gate_note"] = serde_json::json!(note);
                }
                return Ok(result);
            }
            // Source dispatch: "audio" (default — the scaffold's primary,
            // decision 7) or "text" (the text-cue pass). An audio failure
            // surfaces as its own error — retry with source "text" is the
            // operator's choice, never a silent fallback.
            let layer = match source {
                "audio" => {
                    // The recording is uploaded to the provider: admit the
                    // stored path first (a URL is fetched by the audio port).
                    admit_media_source(&bundle.audio_path).await?;
                    transcript_pass::run_speaker_pass_audio(
                        &self.vision_port,
                        &self.template_env,
                        &bundle,
                        model.as_deref(),
                    )
                    .await
                    .map_err(map_pass_error)?
                }
                "text" => transcript_pass::run_speaker_pass(
                    &self.vision_port,
                    &self.template_env,
                    &bundle,
                    mode,
                    model.as_deref(),
                )
                .await
                .map_err(map_pass_error)?,
                other => {
                    return Err(McpToolError::internal(format!(
                        "speaker source '{other}' is enumerated but has no handler"
                    )));
                }
            };
            let record = transcript_store::store_layer(
                driver,
                &transcript_id,
                &TranscriptLayer::Speaker(layer),
            )
            .map_err(map_store_error)?;
            Ok(serde_json::json!({
                "stored": record,
                "pass_stats": transcript_pass::speaker_pass_stats(),
            }))
        })
        .await
    }

    #[tool(
        description = "Re-transcribe a selected word range of a stored transcript (plan §7 Phase 1c): extract the range's audio span, run the configured STT on it (the same transcription path as transcribe_bundle, including upload preconditioning), and land the result as a candidate correction layer — source words are never mutated. Prior correction edits overlapping the range are superseded and listed in the response, never silently merged; disjoint ones are copied verbatim so earlier corrections survive. The range anchors immutable SOURCE word indices (translate working-view selections through the reanchored index map first). As with any cardinality-changing correction, run educt_realign_transcript afterwards to restore timing alignment."
    )]
    pub async fn educt_retranscribe_section(
        &self,
        Parameters(EductRetranscribeSectionRequest {
            transcript_id,
            start_word,
            end_word,
            language,
        }): Parameters<EductRetranscribeSectionRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_retranscribe_section", async {
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; section re-transcribe cannot \
                 anchor a range (NoWordTimings) — store a transcript from \
                 transcribe_bundle first",
            )?;
            let words_count = bundle.words.len();
            let last_word = words_count.saturating_sub(1);
            if start_word > last_word || end_word > last_word {
                return Err(McpToolError::invalid_argument(format!(
                    "word index out of bounds: the range {start_word}..={end_word} must \
                     stay within 0..={last_word}"
                )));
            }
            if start_word > end_word {
                return Err(McpToolError::invalid_argument(format!(
                    "reversed word range: start {start_word} > end {end_word}"
                )));
            }
            let (start_ms, end_ms) =
                word_range_to_time_range(&bundle.words, WordRange::new(start_word, end_word))
                    .map_err(|error| McpToolError::failed_precondition(error.to_string()))?;
            admit_media_source(&bundle.audio_path).await?;
            // ffmpeg's protocol whitelist is file,pipe: a remote recording
            // is captured to a private local snapshot before clipping.
            let snapshot = crate::tools::processing::capture_remote_ffmpeg_input(
                &self.gallery_store,
                &bundle.audio_path,
            )
            .await?;
            let clip_input =
                crate::tools::processing::ffmpeg_input_path(&bundle.audio_path, &snapshot);
            let span = self
                .ffmpeg
                .clip(
                    &clip_input,
                    start_ms as f32 / 1000.0,
                    end_ms as f32 / 1000.0,
                )
                .await
                .map_err(crate::map_media_error)?;
            // The span file is a transport artifact — removed on both the
            // success and failure paths (the preconditioning cleanup's
            // pattern; it must not accumulate in the ffmpeg temp dir).
            let section = self.transcribe_admitted_span(&span, &language, None).await;
            if let Err(error) = std::fs::remove_file(&span) {
                tracing::warn!(
                    target: "hkask.mcp.media.ffmpeg",
                    "failed to remove re-transcribe span artifact {}: {error}",
                    span.display()
                );
            }
            let section = section?;
            let replacement = crate::transcript_retranscribe::replacement_text(&section.words);
            let new_edit = crate::transcript_layers::CorrectionEdit {
                start_word,
                end_word,
                replacement: replacement.clone(),
                reason: "section re-transcribe".to_string(),
            };
            let layers =
                transcript_store::list_layers(driver, &transcript_id).map_err(map_store_error)?;
            let prior = layers.iter().rev().find_map(|record| match &record.layer {
                TranscriptLayer::Correction(layer) => Some(layer),
                _ => None,
            });
            let (edits, superseded) = crate::transcript_retranscribe::merge_over_prior(
                prior.map(|layer| layer.edits.as_slice()).unwrap_or(&[]),
                new_edit,
            );
            let correction = crate::transcript_layers::CorrectionLayer {
                provenance: crate::transcript_layers::LayerProvenance {
                    // The STT model resolves child-locally in the media
                    // router; the layer records the route label, matching
                    // the "deterministic"-style producer labels.
                    model: "configured-stt".to_string(),
                    prompt_template: "educt_retranscribe_section".to_string(),
                    created_at: hkask_types::time::now_rfc3339(),
                },
                edits,
            };
            let record = transcript_store::store_layer(
                driver,
                &transcript_id,
                &TranscriptLayer::Correction(correction),
            )
            .map_err(map_store_error)?;
            let superseded_edits: Vec<serde_json::Value> = superseded
                .iter()
                .map(|edit| {
                    serde_json::json!({
                        "start_word": edit.start_word,
                        "end_word": edit.end_word,
                        "replacement": edit.replacement,
                        "reason": edit.reason,
                    })
                })
                .collect();
            let mut result = serde_json::json!({
                "stored": record,
                "section": {
                    "start_word": start_word,
                    "end_word": end_word,
                    "start_ms": start_ms,
                    "end_ms": end_ms,
                    "text": replacement,
                    "words_count": section.words.len(),
                },
                "superseded_edits": superseded_edits,
            });
            if !superseded.is_empty() {
                result["note"] = serde_json::json!(format!(
                    "{} prior correction edit(s) overlapped the re-transcribed range \
                     and were superseded — they are listed in superseded_edits, \
                     never silently merged",
                    superseded.len()
                ));
            }
            Ok(result)
        })
        .await
    }

    #[tool(
        description = "Run the correction pass over a stored transcript: an LLM proposes text replacements over word ranges for likely speech-to-text errors (mishearings, homophones, garbled fragments). Timings are never touched. The newest stored correction becomes the working derived transcript used by inspection and downstream timed operations when aligned; educt_apply_corrections returns that derived view explicitly. Original source words stay immutable. The output is validated (disjoint, in-bounds) and stored as a CorrectionLayer. The response carries pass stats."
    )]
    pub async fn educt_correction_pass(
        &self,
        Parameters(EductCorrectionPassRequest {
            transcript_id,
            model,
            structured,
        }): Parameters<EductCorrectionPassRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_correction_pass", async {
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; the correction pass cannot \
                 anchor (NoWordTimings) — store a transcript from transcribe_bundle \
                 first",
            )?;
            let mode = if structured.unwrap_or(false) {
                PassMode::Structured
            } else {
                PassMode::PromptSchema
            };
            let layer = transcript_pass::run_correction_pass(
                &self.vision_port,
                &self.template_env,
                &bundle,
                mode,
                model.as_deref(),
            )
            .await
            .map_err(map_pass_error)?;
            let record = transcript_store::store_layer(
                driver,
                &transcript_id,
                &TranscriptLayer::Correction(layer),
            )
            .map_err(map_store_error)?;
            Ok(serde_json::json!({
                "stored": record,
                "pass_stats": transcript_pass::correction_pass_stats(),
            }))
        })
        .await
    }

    #[tool(
        description = "Apply a stored correction layer as a derived working view without modifying source words/timings. Returns aligned working words only when replacement-token cardinality matches the timed source range; otherwise returns an explicit unaligned state. Defaults to the latest correction layer."
    )]
    pub async fn educt_apply_corrections(
        &self,
        Parameters(EductApplyCorrectionsRequest {
            transcript_id,
            layer_id,
        }): Parameters<EductApplyCorrectionsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_apply_corrections", async {
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; corrections cannot anchor \
                 (NoWordTimings)",
            )?;
            let layers =
                transcript_store::list_layers(driver, &transcript_id).map_err(map_store_error)?;
            let (record, correction) =
                select_correction_layer(&layers, &transcript_id, layer_id.as_deref())?;
            let corrected =
                crate::transcript_layers::corrected_text_view(&bundle.words, &correction.edits);
            // Consistency with the working transcript every timed consumer
            // reads: a realignment layer naming THIS correction projects the
            // re-anchored view here too (MF-2) — apply and consumers must
            // never disagree on the same layer.
            let realignment_layer_id = layers
                .iter()
                .filter(|candidate| {
                    matches!(
                        &candidate.layer,
                        TranscriptLayer::Realignment(layer)
                            if layer.correction_layer_id == record.id
                    )
                })
                .max_by(|a, b| {
                    a.created_at
                        .cmp(&b.created_at)
                        .then_with(|| a.id.cmp(&b.id))
                })
                .map(|candidate| candidate.id.clone());
            let (alignment, working_words, alignment_error) = match realignment_layer_id {
                Some(_) => {
                    match crate::transcript_layers::reanchored_corrected_words(
                        &bundle.words,
                        &correction.edits,
                    ) {
                        Ok(words) => (WorkingTranscriptAlignment::ReAnchored, Some(words), None),
                        Err(error) => (
                            WorkingTranscriptAlignment::Unaligned,
                            None,
                            Some(error.to_string()),
                        ),
                    }
                }
                None => {
                    match crate::transcript_layers::aligned_corrected_words(
                        &bundle.words,
                        &correction.edits,
                    ) {
                        Ok(words) => (WorkingTranscriptAlignment::Aligned, Some(words), None),
                        Err(error) => (
                            WorkingTranscriptAlignment::Unaligned,
                            None,
                            Some(error.to_string()),
                        ),
                    }
                }
            };
            Ok(serde_json::json!({
                "corrected_text": corrected,
                "alignment": alignment,
                "alignment_error": alignment_error,
                "realignment_layer_id": realignment_layer_id,
                "working_words": working_words,
                "applied_layer": {
                    "id": record.id,
                    "provenance": record.layer.provenance(),
                    "edits": correction.edits.len(),
                },
            }))
        })
        .await
    }

    #[tool(
        description = "Store a realignment layer recording the decision to project a correction with re-anchored timings: each cardinality-changing edit's replacement tokens are sliced equally across its source range's span, restoring timed consumers (educt_locate, highlighting, SRT) after insert/delete corrections. The immutable source bundle and its timings are never modified; interpolated tokens carry no STT confidence. Refuses an untimed transcript; a no-op on an already-aligned correction. Defaults to the latest correction layer."
    )]
    pub async fn educt_realign_transcript(
        &self,
        Parameters(EductRealignTranscriptRequest {
            transcript_id,
            layer_id,
        }): Parameters<EductRealignTranscriptRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_realign_transcript", async {
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; a realignment cannot \
                 anchor interpolation on an untimed source (NoWordTimings)",
            )?;
            let layers =
                transcript_store::list_layers(driver, &transcript_id).map_err(map_store_error)?;
            let (record, correction) =
                select_correction_layer(&layers, &transcript_id, layer_id.as_deref())?;
            // An already-aligned correction needs no re-anchoring — an
            // honest no-op, not an error.
            if crate::transcript_layers::aligned_corrected_words(&bundle.words, &correction.edits)
                .is_ok()
            {
                return Ok(serde_json::json!({
                    "alignment": "aligned",
                    "note": "correction is already one-for-one aligned; no re-anchoring needed",
                    "applied_layer": {"id": record.id},
                }));
            }
            let realignment =
                TranscriptLayer::Realignment(crate::transcript_layers::RealignmentLayer {
                    provenance: LayerProvenance {
                        model: "deterministic".to_string(),
                        prompt_template: "educt_realign_transcript".to_string(),
                        created_at: hkask_types::time::now_rfc3339(),
                    },
                    correction_layer_id: record.id.clone(),
                });
            let stored = transcript_store::store_layer(driver, &transcript_id, &realignment)
                .map_err(map_store_error)?;
            let working_words = crate::transcript_layers::reanchored_corrected_words(
                &bundle.words,
                &correction.edits,
            )
            .map_err(|error| {
                McpToolError::internal(format!("re-anchoring failed on a validated layer: {error}"))
            })?;
            // The re-anchored words are read through educt_get_transcript
            // or educt_apply_corrections; returning them here cost a
            // megabyte per lecture-length transcript that no caller read.
            Ok(serde_json::json!({
                "alignment": "re_anchored",
                "working_word_count": working_words.len(),
                "stored": stored,
                "reanchored": {
                    "correction_layer_id": record.id,
                    "interpolation": "equal-slice across each edited range's source span",
                    "source_timings": "unchanged — the immutable source bundle is never modified",
                },
            }))
        })
        .await
    }

    #[tool(
        description = "Run semantic selection over the timing-aligned working transcript (the latest correction when present). A natural-language request resolves to validated labeled word ranges; unaligned corrections fail visibly before inference."
    )]
    pub async fn educt_highlight_pass(
        &self,
        Parameters(EductHighlightPassRequest {
            transcript_id,
            request,
            model,
            structured,
        }): Parameters<EductHighlightPassRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_highlight_pass", async {
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; the highlight pass cannot \
                 anchor (NoWordTimings) — store a transcript from transcribe_bundle \
                 first",
            )?;
            let working = working_transcript(driver, &transcript_id, &bundle)?;
            let working_words = working.require_timed_words("educt_highlight_pass")?;
            let mut working_bundle = bundle.clone();
            working_bundle.words = working_words.to_vec();
            working_bundle.full_text = working.text;
            let mode = if structured.unwrap_or(false) {
                PassMode::Structured
            } else {
                PassMode::PromptSchema
            };
            let mut layer = transcript_pass::run_highlight_pass(
                &self.vision_port,
                &self.template_env,
                &working_bundle,
                &request,
                mode,
                model.as_deref(),
            )
            .await
            .map_err(map_pass_error)?;
            // The pass selects over the working view; highlight layers
            // anchor to immutable SOURCE word indices. Translate through
            // the correction projection whenever a correction layer
            // exists — otherwise a cardinality-changing correction makes
            // pass selections overshoot the source space (observed live
            // 2026-10-25: word 568 against a 558-word source). An index
            // the map cannot place passes through unchanged for the
            // store's own validation to reject by name.
            if let Some(correction_layer_id) = working.correction_layer_id.clone() {
                let layers = transcript_store::list_layers(driver, &transcript_id)
                    .map_err(map_store_error)?;
                let (_record, correction) =
                    select_correction_layer(&layers, &transcript_id, Some(&correction_layer_id))?;
                let index_map = reanchored_source_span_map(bundle.words.len(), &correction.edits)
                    .map_err(|error| {
                    McpToolError::internal(format!("re-anchoring index map failed: {error}"))
                })?;
                for highlight in &mut layer.highlights {
                    if let Some((start, _)) = index_map.get(highlight.start_word) {
                        highlight.start_word = *start;
                    }
                    if let Some((_, end)) = index_map.get(highlight.end_word) {
                        highlight.end_word = *end;
                    }
                }
            }
            let record = transcript_store::store_layer(
                driver,
                &transcript_id,
                &TranscriptLayer::Highlight(layer),
            )
            .map_err(map_store_error)?;
            Ok(serde_json::json!({
                "stored": record,
                "pass_stats": transcript_pass::highlight_pass_stats(),
            }))
        })
        .await
    }

    #[tool(
        description = "Compose an EDL (the Reel) from a stored highlight layer, deterministically: each selected highlight becomes a Keep op over its word range, and overlapping selections are union-merged so the Keep ops are disjoint. Optionally filter highlights by exact label; defaults to the latest highlight layer. The composed EDL is validated and stored as an EdlLayer — render it with educt_render_edl."
    )]
    pub async fn educt_edl_from_highlights(
        &self,
        Parameters(EductEdlFromHighlightsRequest {
            transcript_id,
            label,
            layer_id,
        }): Parameters<EductEdlFromHighlightsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_edl_from_highlights", async {
            let driver = &**self.gallery_store.driver();
            load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; an EDL cannot anchor \
                 (NoWordTimings)",
            )?;
            let layers =
                transcript_store::list_layers(driver, &transcript_id).map_err(map_store_error)?;
            let record =
                select_layer_of_kind(&layers, &transcript_id, "highlight", layer_id.as_deref())?;
            let TranscriptLayer::Highlight(highlight) = &record.layer else {
                return Err(McpToolError::internal(
                    "layer kind mismatch after highlight filter",
                ));
            };
            let selected: Vec<&HighlightEntry> = match label.as_deref() {
                Some(label) => highlight
                    .highlights
                    .iter()
                    .filter(|entry| entry.label == label)
                    .collect(),
                None => highlight.highlights.iter().collect(),
            };
            if selected.is_empty() {
                return Err(McpToolError::not_found(format!(
                    "no highlights{} in layer {}",
                    label
                        .as_deref()
                        .map(|label| format!(" labeled {label:?}"))
                        .unwrap_or_default(),
                    record.id
                )));
            }
            // Union-merge the selected ranges: overlapping highlights are
            // fine as annotations, but EDL Keep ops must be disjoint — the
            // union covers exactly the highlighted words.
            let ranges: Vec<WordRange> = selected
                .iter()
                .map(|entry| WordRange::new(entry.start_word, entry.end_word))
                .collect();
            let merged = union_ranges(&ranges);
            let ranges_merged = merged.len();
            let edl = EdlLayer {
                provenance: LayerProvenance {
                    model: "deterministic".to_string(),
                    prompt_template: "educt_edl_from_highlights".to_string(),
                    created_at: hkask_types::time::now_rfc3339(),
                },
                ops: merged
                    .into_iter()
                    .map(|range| EdlEntry {
                        range,
                        op: EdlOp::Keep,
                    })
                    .collect(),
            };
            let stored =
                transcript_store::store_layer(driver, &transcript_id, &TranscriptLayer::Edl(edl))
                    .map_err(map_store_error)?;
            Ok(serde_json::json!({
                "stored": stored,
                "composed_from": {
                    "layer_id": record.id,
                    "highlights_selected": selected.len(),
                    "ranges_merged": ranges_merged,
                    "label_filter": label,
                },
            }))
        })
        .await
    }

    #[tool(
        description = "Render a stored EDL layer to one canonical durable gallery media asset: word ranges map to time ranges and video renders in one source-timeline filter graph so audio and video stay aligned. Audio sources publish a PCM WAV cut on the sample (a PCM source keeps its sample format; other codecs decode to 16-bit). Optional tail_handle_secs (0-5) extends only the final clip's end for an audible word the source timing cuts short. Defaults to the latest EDL layer."
    )]
    pub async fn educt_render_edl(
        &self,
        Parameters(EductRenderEdlRequest {
            transcript_id,
            layer_id,
            tail_handle_secs,
        }): Parameters<EductRenderEdlRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_render_edl", async {
            let _admission = self.admit_heavy_operation()?;
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; an EDL cannot render \
                 (NoWordTimings)",
            )?;
            let layers =
                transcript_store::list_layers(driver, &transcript_id).map_err(map_store_error)?;
            let record = select_layer_of_kind(&layers, &transcript_id, "edl", layer_id.as_deref())?;
            let TranscriptLayer::Edl(edl) = &record.layer else {
                return Err(McpToolError::internal(
                    "layer kind mismatch after EDL filter",
                ));
            };
            // The slice-1 algebra: EDL → keep ranges → clip plan (the only
            // index→time mapping; the render consumes its output).
            let selection_edl = Edl {
                ops: edl.ops.clone(),
            };
            let plan_ms = edl_to_clip_plan(&bundle.words, &selection_edl)
                .map_err(|error| map_selection_error("EDL rejected", error))?;
            if plan_ms.is_empty() {
                return Err(McpToolError::invalid_argument(
                    "EDL cuts the entire transcript — nothing to render",
                ));
            }
            let mut plan_secs = crate::transcript_select::clip_plan_secs(&plan_ms);
            crate::transcript_select::extend_plan_tail_secs(&mut plan_secs, tail_handle_secs)
                .map_err(|error| map_selection_error("tail handle", error))?;

            let media_path = bundle.audio_path.clone();
            crate::admit_media_source(&media_path).await?;
            // ffmpeg's protocol whitelist is file,pipe: a remote recording
            // is captured to a private local snapshot before probing and
            // rendering. The render record keeps the caller's source.
            let snapshot = crate::tools::processing::capture_remote_ffmpeg_input(
                &self.gallery_store,
                &media_path,
            )
            .await?;
            let render_input = crate::tools::processing::ffmpeg_input_path(&media_path, &snapshot);
            let ffmpeg = self.require_ffmpeg()?;
            let audio = source_is_audio_only(ffmpeg, &render_input).await?;
            let (output, format, _intermediates) = crate::assets::render_time_plan(
                ffmpeg,
                &render_input,
                &plan_secs,
                audio,
                "EDL render",
            )
            .await?;
            let effective_params = EdlRenderEffectiveParams {
                transcript_id: &transcript_id,
                edl_layer_id: &record.id,
                source: &media_path,
                clip_plan: &plan_secs,
                clips: plan_secs.len(),
            };
            crate::assets::publish_local_media_with_transcript_render(
                &self.gallery_store,
                &output,
                "educt_render_edl",
                "rendered",
                format,
                &effective_params,
                &transcript_id,
                &record.id,
            )
        })
        .await
    }

    #[tool(
        description = "Publish a durable transcript document with stable export_id and provenance. SRT and WebVTT (word-level karaoke cues) and mapped corpus text use the timing-aligned working transcript; review_csv derives paragraph-block review flags from the latest speaker layer's stored confidences; highlights_csv and web_annotation (W3C Web Annotation JSON with position and quote selectors) anchor to immutable source words; otio serializes a named or latest EDL layer to OpenTimelineIO, and its optional tail_handle_secs (0-5) extends the final clip's end exactly as educt_render_edl does so the timeline matches the rendered media; unaligned corrected text remains exportable for search with an explicit no-range-mapping degradation. Documents stay outside the playable-media gallery."
    )]
    pub async fn educt_export(
        &self,
        Parameters(EductExportRequest {
            transcript_id,
            format,
            layer_id,
            tail_handle_secs,
        }): Parameters<EductExportRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_export", async {
            crate::tools::gallery::require_one_of(
                "format",
                &format,
                &crate::transcript_export::EXPORT_FORMATS,
            )?;
            let driver = &**self.gallery_store.driver();
            let Some((summary, bundle)) = transcript_store::load_transcript(driver, &transcript_id)
                .map_err(map_store_error)?
            else {
                return Err(McpToolError::not_found(format!(
                    "transcript {transcript_id} not found"
                )));
            };
            let export_format = crate::transcript_export::TranscriptExportFormat::parse(&format)
                .ok_or_else(|| {
                    McpToolError::internal(format!(
                        "export format '{format}' is enumerated but has no handler"
                    ))
                })?;
            match export_format {
                crate::transcript_export::TranscriptExportFormat::Srt => {
                    if !summary.has_word_timings {
                        return Err(McpToolError::invalid_argument(
                            "transcript has no word-level timings; SRT cues cannot anchor \
                             (NoWordTimings)",
                        ));
                    }
                    let working = working_transcript(driver, &transcript_id, &bundle)?;
                    let working_words = working.require_timed_words("SRT export")?;
                    let srt = crate::transcript_export::srt_from_words(working_words)
                        .map_err(|error| map_selection_error("SRT export", error))?;
                    let effective_params = SrtExportEffectiveParams {
                        transcript_id: &transcript_id,
                        cues: srt.matches("\n\n").count(),
                        correction_layer_id: working.correction_layer_id.as_deref(),
                    };
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        srt.as_bytes(),
                        &effective_params,
                    )
                }
                crate::transcript_export::TranscriptExportFormat::HighlightsCsv => {
                    let layers = transcript_store::list_layers(driver, &transcript_id)
                        .map_err(map_store_error)?;
                    let highlight_records: Vec<_> = layers
                        .into_iter()
                        .filter(|record| record.layer.kind() == "highlight")
                        .collect();
                    if highlight_records.is_empty() {
                        return Err(McpToolError::not_found(format!(
                            "no highlight layers found for transcript {transcript_id}"
                        )));
                    }
                    let rows = highlight_records
                        .iter()
                        .map(|record| match &record.layer {
                            TranscriptLayer::Highlight(highlight) => highlight.highlights.len(),
                            _ => 0,
                        })
                        .sum::<usize>();
                    let csv =
                        crate::transcript_export::highlights_csv(&bundle.words, &highlight_records)
                            .map_err(|error| map_selection_error("CSV export", error))?;
                    let layer_ids = highlight_records
                        .iter()
                        .map(|record| record.id.clone())
                        .collect::<Vec<_>>();
                    let effective_params = HighlightsExportEffectiveParams {
                        transcript_id: &transcript_id,
                        layer_ids: &layer_ids,
                        rows,
                    };
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        csv.as_bytes(),
                        &effective_params,
                    )
                }
                crate::transcript_export::TranscriptExportFormat::ReviewCsv => {
                    let layers = transcript_store::list_layers(driver, &transcript_id)
                        .map_err(map_store_error)?;
                    let review = crate::transcript_review::derive_review_flags(
                        bundle.words.len(),
                        &layers,
                    );
                    if review.paragraph_layer_id.is_none() {
                        return Err(McpToolError::not_found(format!(
                            "no paragraph layer found for transcript {transcript_id} — review \
                             flags attach to paragraph blocks; run educt_paragraph_pass first"
                        )));
                    }
                    let csv = crate::transcript_export::review_csv(&bundle.words, &review)
                        .map_err(|error| map_selection_error("review CSV export", error))?;
                    let effective_params = ReviewCsvExportEffectiveParams {
                        transcript_id: &transcript_id,
                        paragraph_layer_id: review.paragraph_layer_id.as_deref(),
                        speaker_layer_id: review.speaker_layer_id.as_deref(),
                        threshold: review.threshold,
                        blocks: review.blocks.len(),
                        flagged: review
                            .blocks
                            .iter()
                            .filter(|block| {
                                block.status == crate::transcript_review::ReviewStatus::Flagged
                            })
                            .count(),
                    };
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        csv.as_bytes(),
                        &effective_params,
                    )
                }
                crate::transcript_export::TranscriptExportFormat::CorpusText => {
                    const ALIGNED_COMPOSITION: &str = "run corpus_convert → corpus_chunk → \
                         corpus_embed on this file; corpus_query hits map back to word ranges via \
                         text_to_word_ranges over the timing-aligned working transcript";
                    const TEXT_ONLY_COMPOSITION: &str = "run corpus_convert → corpus_chunk → \
                         corpus_embed on this file; text remains searchable but cannot map back to \
                         word ranges until the transcript is timing-aligned";
                    let working = if summary.has_word_timings {
                        Some(working_transcript(driver, &transcript_id, &bundle)?)
                    } else {
                        None
                    };
                    let (text, word_timings, correction_layer_id, correction_alignment, degradation) =
                        match working {
                            Some(working) if working.words.is_some() => (
                                working.text,
                                true,
                                working.correction_layer_id,
                                working.alignment,
                                None,
                            ),
                            Some(working) => (
                                working.text,
                                false,
                                working.correction_layer_id,
                                working.alignment,
                                Some(format!(
                                    "working transcript is unaligned — {}. Corpus text was exported, but hits cannot map back to word ranges; store a realignment layer via educt_realign_transcript to restore range mapping",
                                    working.alignment_error.as_deref().unwrap_or("unknown alignment error")
                                )),
                            ),
                            None => (
                                bundle.full_text.clone(),
                                false,
                                None,
                                WorkingTranscriptAlignment::Untimed,
                                Some(
                                    "no word-level timings — exported the provider's full_text; corpus hits cannot map back to word ranges (NoWordTimings)".to_string(),
                                ),
                            ),
                        };
                    let effective_params = CorpusExportEffectiveParams {
                        transcript_id: &transcript_id,
                        words: bundle.words.len(),
                        word_timings,
                        correction_layer_id: correction_layer_id.as_deref(),
                        correction_alignment,
                        composition: if word_timings {
                            ALIGNED_COMPOSITION
                        } else {
                            TEXT_ONLY_COMPOSITION
                        },
                    };
                    let mut result = crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        text.as_bytes(),
                        &effective_params,
                    )?;
                    if let Some(degradation) = degradation {
                        result["degradation"] = serde_json::json!(degradation);
                    }
                    Ok(result)
                }
                crate::transcript_export::TranscriptExportFormat::WebVtt => {
                    if !summary.has_word_timings {
                        return Err(McpToolError::invalid_argument(
                            "transcript has no word-level timings; WebVTT karaoke cues cannot \
                             anchor (NoWordTimings)",
                        ));
                    }
                    let working = working_transcript(driver, &transcript_id, &bundle)?;
                    let working_words = working.require_timed_words("WebVTT export")?;
                    let vtt =
                        crate::transcript_export::webvtt_from_words(working_words)
                            .map_err(|error| map_selection_error("WebVTT export", error))?;
                    let effective_params = WebVttExportEffectiveParams {
                        transcript_id: &transcript_id,
                        cues: vtt.matches(" --> ").count(),
                        correction_layer_id: working.correction_layer_id.as_deref(),
                    };
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        vtt.as_bytes(),
                        &effective_params,
                    )
                }
                crate::transcript_export::TranscriptExportFormat::WebAnnotation => {
                    let layers = transcript_store::list_layers(driver, &transcript_id)
                        .map_err(map_store_error)?;
                    let highlight_records: Vec<_> = layers
                        .into_iter()
                        .filter(|record| record.layer.kind() == "highlight")
                        .collect();
                    if highlight_records.is_empty() {
                        return Err(McpToolError::not_found(format!(
                            "no highlight layers found for transcript {transcript_id}"
                        )));
                    }
                    let collection = crate::transcript_export::web_annotation_collection(
                        &bundle.words,
                        &highlight_records,
                        &format!("urn:hkask:transcript:{transcript_id}"),
                    )
                    .map_err(|error| map_selection_error("Web Annotation export", error))?;
                    let layer_ids = highlight_records
                        .iter()
                        .map(|record| record.id.clone())
                        .collect::<Vec<_>>();
                    let annotations = collection["items"]
                        .as_array()
                        .map(|items| items.len())
                        .unwrap_or(0);
                    let effective_params = WebAnnotationExportEffectiveParams {
                        transcript_id: &transcript_id,
                        layer_ids: &layer_ids,
                        annotations,
                    };
                    let content = serde_json::to_vec_pretty(&collection).map_err(|error| {
                        McpToolError::internal(format!(
                            "serialize web annotation collection: {error}"
                        ))
                    })?;
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        &content,
                        &effective_params,
                    )
                }
                crate::transcript_export::TranscriptExportFormat::Otio => {
                    let layers = transcript_store::list_layers(driver, &transcript_id)
                        .map_err(map_store_error)?;
                    // The reel to serialize: the caller's named EDL layer, or
                    // the latest stored EDL layer (list_layers is oldest-first).
                    let edl_record = match layer_id.as_deref() {
                        Some(id) => layers.iter().find(|record| record.id == id),
                        None => layers
                            .iter()
                            .rev()
                            .find(|record| record.layer.kind() == "edl"),
                    };
                    let Some(edl_record) = edl_record else {
                        return Err(McpToolError::not_found(match layer_id.as_deref() {
                            Some(id) => {
                                format!("no edl layer {id} found for transcript {transcript_id}")
                            }
                            None => format!(
                                "no edl layer found for transcript {transcript_id} — compose a \
                                 reel first"
                            ),
                        }));
                    };
                    let TranscriptLayer::Edl(edl) = &edl_record.layer else {
                        return Err(McpToolError::invalid_argument(format!(
                            "layer {} is a {} layer, not an edl layer — the otio format \
                             serializes composed reels",
                            edl_record.id,
                            edl_record.layer.kind()
                        )));
                    };
                    let timeline = crate::transcript_export::otio_timeline(
                        &bundle.words,
                        edl,
                        &summary.media_path,
                        &edl_record.id,
                        tail_handle_secs,
                    )
                    .map_err(|error| map_selection_error("OTIO export", error))?;
                    let clips = timeline["tracks"]["children"]
                        .as_array()
                        .and_then(|tracks| tracks.first())
                        .and_then(|track| track["children"].as_array())
                        .map(|children| children.len())
                        .unwrap_or(0);
                    // The same refusal educt_render_edl gives the same EDL.
                    if clips == 0 {
                        return Err(McpToolError::invalid_argument(
                            "EDL cuts the entire transcript — nothing to serialize",
                        ));
                    }
                    let effective_params = OtioExportEffectiveParams {
                        transcript_id: &transcript_id,
                        edl_layer_id: &edl_record.id,
                        clips,
                        tail_handle_secs,
                    };
                    let content = serde_json::to_vec_pretty(&timeline).map_err(|error| {
                        McpToolError::internal(format!("serialize otio timeline: {error}"))
                    })?;
                    crate::transcript_export::publish_document(
                        driver,
                        &transcript_id,
                        export_format,
                        &content,
                        &effective_params,
                    )
                }
            }
        })
        .await
    }

    #[tool(
        description = "Locate a quoted passage in the timing-aligned working transcript, deterministically. Returns every word-aligned match and time range with the index basis declared; pass basis=\"source\" for source-word indices (what correction-layer edits need) — converted through the re-anchored index map on a realigned view. Ambiguity is surfaced, unaligned corrections fail visibly, and no model guesses timestamps."
    )]
    pub async fn educt_locate(
        &self,
        Parameters(EductLocateRequest {
            transcript_id,
            text,
            basis,
        }): Parameters<EductLocateRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "educt_locate", async {
            let basis = basis.as_deref().unwrap_or("working");
            crate::tools::gallery::require_one_of("basis", basis, &crate::types::LOCATE_BASES)?;
            let requested_source_basis = basis == "source";
            if text.trim().is_empty() {
                return Err(McpToolError::invalid_argument(
                    "text must name the passage to locate; it is blank",
                ));
            }
            let driver = &**self.gallery_store.driver();
            let bundle = load_timed_transcript(
                driver,
                &transcript_id,
                "transcript has no word-level timings; a quote cannot map to a media \
                 range (NoWordTimings)",
            )?;
            let working = working_transcript(driver, &transcript_id, &bundle)?;
            let working_words = working.require_timed_words("educt_locate")?;
            // The index-basis declaration, never a silent working-view basis
            // (observed 2026-11-02: researcher corrections authored against
            // realigned indices landed shifted by the cumulative
            // cardinality delta — locate never said which space it
            // indexed). `Original` means the working words ARE the source
            // words; `Aligned` corrections are 1:1 by construction
            // (`aligned_corrected_words` refuses token-count mismatches),
            // so working indices equal source indices there too.
            let (view_basis, view_note): (&str, Option<&str>) = match working.alignment {
                WorkingTranscriptAlignment::Original => ("source", None),
                WorkingTranscriptAlignment::Aligned => (
                    "aligned_working",
                    Some(
                        "a count-neutral correction is applied; working indices equal \
                         source indices",
                    ),
                ),
                WorkingTranscriptAlignment::ReAnchored => (
                    "realigned_working",
                    Some(
                        "ranges index the re-anchored working view, NOT source words — \
                         pass basis=\"source\" for source-index ranges (correction-layer \
                         edits anchor to source indices)",
                    ),
                ),
                // require_timed_words refused both before here.
                WorkingTranscriptAlignment::Unaligned | WorkingTranscriptAlignment::Untimed => {
                    ("unavailable", None)
                }
            };
            let source_word_count = bundle.words.len();
            let working_word_count = working_words.len();
            // basis="source" on a re-anchored view: convert through the
            // same projection walk that built the working words. On every
            // other view the working indices already equal source indices.
            let source_index_map = if requested_source_basis
                && matches!(working.alignment, WorkingTranscriptAlignment::ReAnchored)
            {
                let layers = transcript_store::list_layers(driver, &transcript_id)
                    .map_err(map_store_error)?;
                let (_record, correction) = select_correction_layer(
                    &layers,
                    &transcript_id,
                    working.correction_layer_id.as_deref(),
                )?;
                let map = reanchored_source_span_map(bundle.words.len(), &correction.edits)
                    .map_err(|error| {
                        McpToolError::internal(format!(
                            "impossible: the re-anchored projection behind the working view \
                             failed to rebuild: {error}"
                        ))
                    })?;
                if map.len() != working_word_count {
                    return Err(McpToolError::internal(format!(
                        "impossible: the re-anchored index map covers {} tokens against \
                         a {}-token working view",
                        map.len(),
                        working_word_count
                    )));
                }
                Some(map)
            } else {
                None
            };
            let ranges = text_to_word_ranges(working_words, &text);
            if ranges.is_empty() {
                let mut response = serde_json::json!({
                    "status": "no_match",
                    "ranges": [],
                    "count": 0,
                    "index_basis": view_basis,
                    "working_view": view_basis,
                    "source_word_count": source_word_count,
                    "working_word_count": working_word_count,
                    "cardinality_changed": working_word_count != source_word_count,
                    "note": "no word-aligned match — quote the rendered form exactly \
                             (punctuation included)",
                });
                if let Some(view_note) = view_note {
                    response["view_note"] = serde_json::json!(view_note);
                }
                return Ok(response);
            }
            let mut located = Vec::with_capacity(ranges.len());
            for range in ranges {
                let (start_ms, end_ms) = word_range_to_time_range(working_words, range).map_err(
                    |error| match error {
                        crate::transcript_select::SelectionError::InvertedTimeRange { .. } => {
                            map_selection_error("educt_locate", error)
                        }
                        _ => McpToolError::internal(format!(
                            "impossible: text_to_word_ranges produced an out-of-bounds \
                             range: {error}"
                        )),
                    },
                )?;
                // basis="source": the working range maps to its source
                // range's min..max — expansion and contraction edges map
                // coarsely (every token of an expansion attributes to the
                // source word it replaced).
                let (start_word, end_word, working_range) = match &source_index_map {
                    Some(map) => {
                        let slice =
                            map.get(range.start_word..=range.end_word).ok_or_else(|| {
                                McpToolError::internal(
                                    "impossible: a locate range escaped the index map",
                                )
                            })?;
                        let start_word = slice.iter().map(|(s, _)| *s).min().ok_or_else(|| {
                            McpToolError::internal("impossible: an empty index-map slice")
                        })?;
                        let end_word = slice.iter().map(|(_, e)| *e).max().ok_or_else(|| {
                            McpToolError::internal("impossible: an empty index-map slice")
                        })?;
                        (
                            start_word,
                            end_word,
                            Some((range.start_word, range.end_word)),
                        )
                    }
                    None => (range.start_word, range.end_word, None),
                };
                let mut entry = serde_json::json!({
                    "start_word": start_word,
                    "end_word": end_word,
                    "start_ms": start_ms,
                    "end_ms": end_ms,
                });
                if let Some((working_start_word, working_end_word)) = working_range {
                    entry["working_start_word"] = serde_json::json!(working_start_word);
                    entry["working_end_word"] = serde_json::json!(working_end_word);
                }
                located.push(entry);
            }
            let mut response = serde_json::json!({
                "status": "located",
                "ranges": located,
                "count": located.len(),
                "index_basis": if requested_source_basis {
                    "source"
                } else {
                    view_basis
                },
                "working_view": view_basis,
                "source_word_count": source_word_count,
                "working_word_count": working_word_count,
                "cardinality_changed": working_word_count != source_word_count,
            });
            if let Some(view_note) = view_note {
                response["view_note"] = serde_json::json!(view_note);
            }
            if source_index_map.is_some() {
                response["note"] = serde_json::json!(
                    "source-index ranges converted from the working view through the \
                     re-anchored index map; expansion and contraction edges map coarsely \
                     (a working range collapses to its source range's min..max)"
                );
            }
            Ok(response)
        })
        .await
    }
}
