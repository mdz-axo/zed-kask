use super::super::*;

impl MediaViewer {
    /// Load the open recording's visual transcript via `layers_transcript`
    /// (S1's reading surface): one time-ordered event list across layer
    /// kinds. The last-good log stays visible while a reload is in flight;
    /// a malformed payload rejects visibly and never degrades to an empty
    /// success.
    pub(in crate::media_viewer) fn load_visual_events(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.transcript.as_ref() else {
            return;
        };
        let media_path = state.media_path.clone();
        let Some(epoch) = self
            .visual_events_request
            .begin(RequestOwner::VisualEvents(media_path.clone()))
        else {
            return;
        };
        let Some(invoker) = hkask_tool_invoker::shared_tool_invoker() else {
            self.apply_visual_events_result(
                epoch,
                Err("Tool invoker not wired — panel cannot read the visual transcript.".into()),
                cx,
            );
            return;
        };
        cx.notify();
        // The dispatch pins the maximum page (`MAX_LAYERS_TRANSCRIPT_LIMIT` —
        // the server's 1..=1000 cap): the event log never reads a silent
        // 200-event default prefix. Longer logs still page — the list's
        // bottom truncation note names what the page omits.
        let task = invoker.invoke_tool(
            MEDIA_SERVER,
            "layers_transcript",
            serde_json::to_value(hkask_media::wire::LayersTranscriptRequest {
                media_path,
                kind: None,
                time_range: None,
                limit: Some(hkask_media::media_limits::MAX_LAYERS_TRANSCRIPT_LIMIT),
                resume_from: None,
            })
            .expect("LayersTranscriptRequest serializes"),
        );
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(text) => match hkask_types::tool_response::parse_tool_response(&text) {
                    Some(value) => parse_visual_events(&value),
                    None => Err("layers_transcript returned no parsable data.".to_string()),
                },
                Err(error) => Err(format!("layers_transcript failed: {}", error.message())),
            };
            this.update(cx, |this, cx| {
                this.apply_visual_events_result(epoch, result, cx)
            })
            .log_err();
        })
        .detach();
    }

    /// The event-log load's result gate: owned epochs only. A committed
    /// reload clears the index-keyed span selection — the operator
    /// re-clicks rather than selecting against shifted indexes.
    pub(in crate::media_viewer) fn apply_visual_events_result(
        &mut self,
        epoch: u64,
        result: Result<VisualEventsState, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.visual_events_request.owns(epoch) {
            return;
        }
        match result {
            Ok(state) => {
                self.event_selection_anchor = None;
                self.event_selection_span = None;
                self.visual_events = Some(state);
                self.visual_events_request.complete(epoch, Ok(()));
            }
            Err(error) => {
                self.visual_events_request.complete(epoch, Err(error));
            }
        }
        cx.notify();
    }

    /// The event-click state machine under the same two-mode interaction
    /// model as the word pane (S4 part-2): seek-only when selection mode is
    /// off; anchor → span when on; a repeated click on the anchor clears
    /// the pending selection; while the label editor is open, clicks are
    /// inert. Pure so the state machine is pin-testable.
    pub(in crate::media_viewer) fn handle_event_click(&self, clicked: usize) -> EventClickOutcome {
        if self.highlight_edit.is_some() {
            return EventClickOutcome::EditorOpen;
        }
        if !self.selection_mode {
            return EventClickOutcome::SeekOnly;
        }
        let Some(events) = self
            .visual_events
            .as_ref()
            .map(|state| state.events.as_slice())
        else {
            return EventClickOutcome::SeekOnly;
        };
        match self.event_selection_anchor {
            None => match events.get(clicked) {
                Some(_) => EventClickOutcome::AnchorSet(clicked),
                // A stale anchor index against a reloaded list re-anchors
                // on the clicked row rather than guessing.
                None => EventClickOutcome::SpanRejected,
            },
            Some(anchor) if anchor == clicked => EventClickOutcome::AnchorCleared,
            Some(anchor) => match (events.get(anchor), events.get(clicked)) {
                (Some(first), Some(last)) => {
                    let start = first.start_sec.min(last.start_sec);
                    let end = first.end_or_start().max(last.end_or_start());
                    if end <= start {
                        EventClickOutcome::SpanRejected
                    } else {
                        EventClickOutcome::SpanSelected {
                            start_sec: start,
                            end_sec: end,
                        }
                    }
                }
                _ => EventClickOutcome::SpanRejected,
            },
        }
    }

    /// An event row was clicked in the visual-transcript surface: dispatch
    /// by the selection state machine — seek outside select mode (the
    /// word pane's click-to-seek discipline over the same bound player),
    /// build the span inside it, ignore clicks while the label editor is
    /// open.
    pub(in crate::media_viewer) fn event_clicked(
        &mut self,
        index: usize,
        start_sec: f64,
        cx: &mut Context<Self>,
    ) {
        match self.handle_event_click(index) {
            EventClickOutcome::SeekOnly => {
                self.seek_workspace_transcript((start_sec * 1000.0) as u64, cx);
            }
            EventClickOutcome::AnchorSet(event) => {
                self.event_selection_anchor = Some(event);
                self.status = Some(
                    "Click the last event to finish the span, then tag it or redact it.".into(),
                );
                cx.notify();
            }
            EventClickOutcome::AnchorCleared => {
                self.event_selection_anchor = None;
                self.status = Some("Span selection cleared.".into());
                cx.notify();
            }
            EventClickOutcome::EditorOpen => {
                self.status = Some("Label editor open — Enter confirms, Escape cancels.".into());
                cx.notify();
            }
            EventClickOutcome::SpanSelected { start_sec, end_sec } => {
                self.event_selection_anchor = None;
                self.event_selection_span = Some((start_sec, end_sec));
                self.status = Some(
                    "Span selected — Tag span names it; arm a Target and Redact span to redact."
                        .into(),
                );
                cx.notify();
            }
            EventClickOutcome::SpanRejected => {
                self.event_selection_anchor = None;
                self.status =
                    Some("That span is empty — pick two events whose ranges cover time.".into());
                cx.notify();
            }
        }
    }

    /// Arm (or re-arm) the redaction target from one box-carrying event row
    /// — criterion 3's "select target". Only events carrying a normalized
    /// box can arm; the refusal names the requirement.
    pub(in crate::media_viewer) fn arm_redaction_target(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self
            .visual_events
            .as_ref()
            .and_then(|state| state.events.get(index))
        else {
            return;
        };
        let Some(box_norm) = row.box_norm else {
            self.status = Some("Only events carrying a box can arm a redaction target.".into());
            cx.notify();
            return;
        };
        let label = row
            .object_label
            .clone()
            .unwrap_or_else(|| row.searchable_text.clone());
        self.redaction_target = Some(RedactionTarget {
            label: label.clone(),
            box_norm,
            source_ref: row.source_ref(),
        });
        self.status = Some(format!(
            "Target armed: {label} — select a span, then Redact span."
        ));
        cx.notify();
    }

    /// Open the label editor over the pending event span (criterion 2's
    /// authoring arm) — the same modal editor as the word pane's create
    /// flow; Enter confirms, Escape cancels.
    pub(in crate::media_viewer) fn open_event_span_tag_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((start_sec, end_sec)) = self.event_selection_span else {
            return;
        };
        self.open_label_editor(
            HighlightEdit {
                kind: HighlightEditKind::EventTag { start_sec, end_sec },
                buffer: LabelBuffer::default(),
            },
            window,
            cx,
        );
    }

    /// Author a researcher tag over the selected span through
    /// `layers_store` (criterion 2): kind `researcher`, provenance model
    /// `"user"` — a human act, never machine-authored (design §3) — one
    /// item over the span whose searchable text keys the label. The event
    /// log reloads with the stored tag on success.
    pub(in crate::media_viewer) fn create_event_tag(
        &mut self,
        start_sec: f64,
        end_sec: f64,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.transcript.as_ref() else {
            return;
        };
        let (media_path, gallery_asset_id) =
            (state.media_path.clone(), state.gallery_asset_id.clone());
        let epoch = match self.begin_edit("layers_store") {
            Ok(epoch) => epoch,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.edit_progress = Some("Storing researcher tag…".into());
        let Some(invoker) = hkask_tool_invoker::shared_tool_invoker() else {
            self.apply_event_authoring_result(
                epoch,
                Err("Tool invoker not wired — panel cannot author tags.".into()),
                cx,
            );
            return;
        };
        cx.notify();
        let task = invoker.invoke_tool(
            MEDIA_SERVER,
            "layers_store",
            researcher_tag_params(
                &media_path,
                gallery_asset_id.as_deref(),
                start_sec,
                end_sec,
                &label,
            ),
        );
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(text) => match hkask_types::tool_response::parse_tool_response(&text) {
                    Some(value) => value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(|_| String::new())
                        .ok_or_else(|| {
                            "layers_store returned no layer id for the tag.".to_string()
                        }),
                    None => Err("layers_store returned no parsable data.".to_string()),
                },
                Err(error) => Err(format!("layers_store failed: {}", error.message())),
            };
            this.update(cx, |this, cx| {
                this.apply_event_authoring_result(epoch, result, cx)
            })
            .log_err();
        })
        .detach();
    }

    /// The tag authoring's result gate: owned epochs only; success clears
    /// the consumed span and reloads the event log so the stored tag lands
    /// in it (a researcher layer over the same recording).
    pub(in crate::media_viewer) fn apply_event_authoring_result(
        &mut self,
        epoch: u64,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.edit_request.owns(epoch) {
            return;
        }
        self.edit_progress = None;
        match result {
            Ok(_acknowledgement) => {
                self.status =
                    Some("Researcher tag stored — the visual transcript reloads with it.".into());
                self.edit_request.complete(epoch, Ok(()));
                self.event_selection_anchor = None;
                self.event_selection_span = None;
                self.load_visual_events(cx);
            }
            Err(error) => {
                self.status = Some(error);
                self.edit_request
                    .complete(epoch, Err("tag authoring failed".to_string()));
            }
        }
        cx.notify();
    }

    /// Author an approved redaction decision over the selected span and
    /// dispatch the render (criterion 3): a two-invoke chain under the
    /// single edit admission, exactly the reel-compose precedent — store
    /// the decision layer via `layers_store` (kind `researcher`, model
    /// `"user"`, one approved item carrying the S3 vocabulary: op redact,
    /// status approved, effect, box target, source-tag lineage), then
    /// render via `layers_render_redactions` with the STORED LAYER ID
    /// (required — the render consumes an approved decision layer, never
    /// free parameters). The armed target names the box; the pending span
    /// names the range.
    pub(in crate::media_viewer) fn dispatch_redaction_render(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.transcript.as_ref() else {
            return;
        };
        let Some(target) = self.redaction_target.clone() else {
            self.status = Some("Arm a target first — click Target on an event with a box.".into());
            cx.notify();
            return;
        };
        let Some(span) = self.event_selection_span else {
            self.status = Some("Select a span first — Select span, then click two events.".into());
            cx.notify();
            return;
        };
        let (media_path, gallery_asset_id) =
            (state.media_path.clone(), state.gallery_asset_id.clone());
        let effect = self.redaction_effect;
        let epoch = match self.begin_edit("layers_store") {
            Ok(epoch) => epoch,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.edit_progress = Some("Authoring redaction decision & rendering…".into());
        let Some(invoker) = hkask_tool_invoker::shared_tool_invoker() else {
            self.apply_redaction_render_result(
                epoch,
                Err("Tool invoker not wired — panel cannot redact.".into()),
                cx,
            );
            return;
        };
        cx.notify();
        let store_task = invoker.invoke_tool(
            MEDIA_SERVER,
            "layers_store",
            redaction_decision_params(
                &media_path,
                gallery_asset_id.as_deref(),
                &target,
                span,
                effect,
            ),
        );
        cx.spawn(async move |this, cx| {
            fn finish(
                this: &gpui::WeakEntity<MediaViewer>,
                epoch: u64,
                result: Result<RedactionRenderOutcome, String>,
                cx: &mut gpui::AsyncApp,
            ) {
                this.update(cx, |viewer, cx| {
                    viewer.apply_redaction_render_result(epoch, result, cx)
                })
                .log_err();
            }
            let store_text = match store_task.await {
                Ok(text) => text,
                Err(error) => {
                    finish(
                        &this,
                        epoch,
                        Err(format!("layers_store failed: {}", error.message())),
                        cx,
                    );
                    return;
                }
            };
            let Some(layer_id) = hkask_types::tool_response::parse_tool_response(&store_text)
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(serde_json::Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string)
                })
            else {
                finish(
                    &this,
                    epoch,
                    Err("layers_store returned no layer id for the redaction decision.".into()),
                    cx,
                );
                return;
            };
            let render_task = invoker.invoke_tool(
                MEDIA_SERVER,
                "layers_render_redactions",
                serde_json::to_value(hkask_media::wire::LayersRenderRedactionsRequest {
                    media_path,
                    layer_id,
                })
                .expect("LayersRenderRedactionsRequest serializes"),
            );
            let render_text = match render_task.await {
                Ok(text) => text,
                Err(error) => {
                    finish(
                        &this,
                        epoch,
                        Err(format!(
                            "layers_render_redactions failed: {}",
                            error.message()
                        )),
                        cx,
                    );
                    return;
                }
            };
            let outcome = match hkask_types::tool_response::parse_tool_response(&render_text) {
                Some(value) => {
                    parse_redaction_render(&value).map(|summary| RedactionRenderOutcome {
                        // The raw render text rides along: the applied result
                        // routes it through the display-hint ingestion so the
                        // rendered asset lands as a playable panel asset,
                        // exactly as a composed reel does.
                        render_text,
                        summary,
                    })
                }
                None => Err("layers_render_redactions returned no parsable data.".to_string()),
            };
            finish(&this, epoch, outcome, cx);
        })
        .detach();
    }

    /// The redaction chain's result gate: owned epochs only. Success
    /// commits the review/lineage summary, ingests the render's display
    /// hints (landing the rendered asset), surfaces the render counts,
    /// clears the consumed span, and reloads the event log (the decision
    /// layer is a researcher layer over the same recording — its items
    /// appear in the log).
    pub(in crate::media_viewer) fn apply_redaction_render_result(
        &mut self,
        epoch: u64,
        result: Result<RedactionRenderOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.edit_request.owns(epoch) {
            return;
        }
        self.edit_progress = None;
        match result {
            Ok(outcome) => {
                let RedactionRenderOutcome {
                    render_text,
                    summary,
                } = outcome;
                self.ingest_tool_result(
                    &Value::String(render_text),
                    "layers_render_redactions",
                    cx,
                );
                self.status = Some(format!(
                    "Redaction rendered — {} decision(s), {} segment(s) re-encoded, \
                     {} stream-copied. The visual transcript reloads.",
                    summary.decisions_rendered,
                    summary.reencoded_segments,
                    summary.stream_copied_segments
                ));
                self.redaction_render = Some(summary);
                self.edit_request.complete(epoch, Ok(()));
                self.event_selection_anchor = None;
                self.event_selection_span = None;
                self.load_visual_events(cx);
            }
            Err(error) => {
                self.status = Some(error);
                self.edit_request
                    .complete(epoch, Err("redaction render failed".to_string()));
            }
        }
        cx.notify();
    }
}
