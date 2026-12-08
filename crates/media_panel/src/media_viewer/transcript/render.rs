use super::super::*;

impl MediaViewer {
    /// The transcript sub-surface of the asset workspace (T3, S3a): the
    /// open transcript's working view rendered as paragraph blocks with
    /// speaker labels and a layers strip, INSIDE the workspace — the
    /// reading list replaces the plain player area while the header, the
    /// edit toolbar, and the inspector pane stay the recording's (the
    /// ruling: you select an asset and stay with it). The player inside
    /// the list's header rows is the recording's shared player (S3b: the
    /// same viz-core-registry widget the workspace and inline renders use
    /// — one player per media identity, rebound through the R3 body,
    /// suspended on leave; D1). Alignment degradations surface as visible
    /// status notes, never silence (D5); click-to-seek and follow-along
    /// land with the S3b hit-testing element. An unlinked transcript
    /// renders here too — reachable, with its own degradation copy,
    /// never silently hidden.
    pub(in crate::media_viewer) fn render_transcript_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // The search input's focus handle (S3) — created on first need, and
        // its focus/blur listeners registered with it on the same first
        // render (`ensure_transcript_search_focus_listeners` — idempotent).
        // Registering at render (not from the input's click handler) keeps
        // keyboard-driven focus covered: an arrow/tab arrival at the input
        // suspends follow exactly like a click. Placed before the state
        // borrow (the registration takes &mut self). The header's search
        // row reads the stored handle.
        if self.transcript_search_focus.is_none() {
            self.transcript_search_focus = Some(cx.focus_handle());
        }
        self.ensure_transcript_search_focus_listeners(window, cx);
        let Some(state) = self.transcript.as_ref() else {
            // The caller (render_workspace) opens the sub-surface only
            // with a transcript loaded; keep the function total anyway.
            return div().into_any_element();
        };
        // The workspace media body is the RECORDING's (R3) — the header's
        // name and hint derive from the same linkage, all read before the
        // widget binding mutates the viewer.
        let body = self.workspace_media_body(state);
        let recording = self.recording_asset(state).cloned();
        let recording_name = match recording.as_ref() {
            Some(asset) => recording_display_name(&asset.src),
            None => recording_display_name(&state.media_path),
        };
        let tool_label = recording.as_ref().map(|asset| asset.tool.to_string());
        let unlinked = recording.is_none();
        if self.media_widget_body.as_deref() != Some(body.as_str()) {
            match hkask_viz_core::shared_media_widget(&body, window, cx) {
                Some(widget) => {
                    self.media_widget = Some(widget);
                    self.media_widget_body = Some(body);
                }
                None => {
                    // Degradation surfaced, never silent: the transcript text
                    // still renders without the player.
                    self.media_widget = None;
                    self.media_widget_body = None;
                }
            }
        }
        let widget = self.media_widget.clone();
        if let Some(widget) = &widget {
            apply_media_widget_settings(widget, cx);
        }
        // The sub-surface's header: the close affordance returns to the
        // plain asset workspace; the recording's name flows from the
        // gallery asset (R3) and falls to the stored media_path when
        // unlinked — the hint names what the player follows. The inspector
        // toggle keeps the pane reachable while reading (T3).
        let close = div()
            .id("media-transcript-close")
            .debug_selector(|| "media-transcript-close".into())
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from("← Close transcript"))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_transcript_workspace(cx);
            }));
        let header = h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().colors().element_active)
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(close)
            .child(
                Label::new(SharedString::from(recording_name))
                    .size(LabelSize::Small)
                    .color(ui::Color::Default)
                    .flex_1()
                    .truncate(),
            )
            .when(unlinked, |el| {
                el.child(
                    Label::new(SharedString::from(
                        "unlinked recording — the player follows the stored media path",
                    ))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Hint)
                    .truncate(),
                )
            })
            .when_some(tool_label, |el, tool| {
                el.child(
                    Label::new(SharedString::from(tool))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Hint)
                        .truncate(),
                )
            })
            .child(self.workspace_inspector_toggle(cx));
        // The edit toolbar serves the same shared player while the
        // recording is the workspace's selected asset (open_transcript
        // selects it, T3); an unlinked transcript has no gallery asset for
        // the trim/concat actions — honest absence, not a dead toolbar.
        let recording_selected = recording.as_ref().is_some_and(|asset| {
            self.selected
                .and_then(|ix| self.assets.get(ix))
                .is_some_and(|selected| selected.gallery_asset_id == asset.gallery_asset_id)
        });
        let toolbar = match (recording_selected, recording.as_ref(), widget.as_ref()) {
            (true, Some(asset), Some(widget)) => Some(self.render_edit_toolbar(widget, asset, cx)),
            _ => None,
        };
        // The label input's focus handle, created on first need (pure tests
        // construct the viewer without a GPUI context).
        let label_input_focus = self
            .label_input_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // The selection popover's focus handle — the same lazy idiom.
        let selection_popover_focus = self
            .selection_popover_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // The right-click context menu's focus handle — the same lazy idiom.
        let context_menu_focus = self
            .context_menu_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // The open label editor (S4-3) stays pinned above the list —
        // always in view while a create or rename is pending.
        let pending_editor = self.highlight_edit.clone();
        // The open selection popover (S2) pins beside it — the completed
        // range's action tray. The render carries the excerpt and the
        // include toggle's CURRENT label ("Include in reel" vs "Remove
        // from reel" over an included highlight's exact range); the
        // actions read the range from the tray state, not from the render.
        let pending_popover = self.selection_popover.map(|(start_word, end_word)| {
            let excerpt = transcript_range_excerpt(state, start_word, end_word);
            let include_label = if self.reel_clips.iter().any(|clip| {
                clip.include && clip.start_word == start_word && clip.end_word == end_word
            }) {
                "Remove from reel"
            } else {
                "Include in reel"
            };
            // The in-reel strike arm (S6) needs the completed range inside
            // exactly one INCLUDED clip.
            let strike_in_clip = self
                .reel_clips
                .iter()
                .filter(|clip| {
                    clip.include && clip.start_word <= start_word && end_word <= clip.end_word
                })
                .count()
                == 1;
            // The tray's action set follows the view's mode (S5): the
            // correction-only set on re_anchored views.
            let correct_only =
                selection_tray_mode(&state.alignment) == Ok(SelectionTrayMode::CorrectOnly);
            (excerpt, include_label, strike_in_clip, correct_only)
        });
        // The whole sub-surface content (header rows, surface body rows,
        // annotation sections) renders as ONE virtualized list (S3d):
        // everything scrolls together exactly as the workspace always
        // did. On the word surface, timed blocks are interactive text —
        // every word is a click range that seeks the bound player to its
        // start (S3b-2), the word containing the playback position carries
        // the follow-along mark (S3c), and the follow task keeps the marked
        // block in view through the list state. On the events surface
        // (S5) the body rows are the visual-transcript events — click an
        // event to seek to its start, the same seek discipline — and the
        // tail is the authoring section.
        let blocks = Arc::new(build_pane_blocks(state));
        let events = Arc::new(
            self.visual_events
                .as_ref()
                .map(|state| state.events.clone())
                .unwrap_or_default(),
        );
        let item_count = match self.transcript_surface {
            TranscriptSurface::Words => {
                WORKSPACE_HEADER_ITEMS + blocks.len() + WORKSPACE_LIST_TAIL_ITEMS
            }
            TranscriptSurface::Events => {
                WORKSPACE_HEADER_ITEMS
                    + events.len()
                    + WORKSPACE_EVENTS_TAIL_ITEMS
                    + usize::from(self.visual_events_truncated())
            }
        };
        if self.transcript_list_count != item_count {
            self.transcript_list.reset(item_count);
            self.transcript_list_count = item_count;
            self.follow_reveals_in_flight = 0;
            self.follow_scroll_baseline = self.transcript_list.logical_scroll_top();
        }
        let list_state = self.transcript_list.clone();
        let workspace_items = cx.processor(move |this, ix, _window, cx| {
            this.render_workspace_list_item(ix, blocks.as_slice(), events.as_slice(), cx)
        });
        let workspace_list = gpui::list(list_state, workspace_items)
            .flex_1()
            .min_h_0()
            .p_3();
        let mut workspace = v_flex()
            .id("media-viewer-transcript")
            .flex_1()
            .min_h_0()
            // S2: press-and-release drag selection over the word surface.
            // The surface root spans every block plus the toolbar, so a
            // press anywhere in the surface resets or arms the pending
            // drag from the exact word hover (None outside words cancels a
            // stale drag — including one left mid-drag on the toolbar),
            // and a release anywhere in the surface completes it:
            // cross-word releases open the label editor on the union
            // range, same-word releases stay plain clicks
            // (InteractiveText seeks through its own click).
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.word_drag_anchor = if this.highlight_edit.is_some() {
                        None
                    } else {
                        this.drag_last_word
                    };
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _event, window, cx| {
                    this.word_drag_released(window, cx);
                }),
            )
            // S8: right-click opens the context menu — the pointer
            // alternative to the select-then-tray gesture. The press
            // remembers the hovered word as the menu's fallback target;
            // the release resolves the range (an open tray or pending
            // anchor wins over the hovered word) and opens the menu.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _event, _window, cx| {
                    this.context_menu_fallback = this.drag_last_word;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, _event, window, cx| {
                    this.open_context_menu(window, cx);
                }),
            );
        // The pinned interaction band (the composed two-pane fix,
        // 2026-11-07): the player, the surface/mode chips, and the search
        // input pin ABOVE the list — master-detail inside the
        // sub-surface: the player is the persistent master object; the
        // transcript is the navigated detail. The follow-along's deep
        // reveals scroll the text BENEATH the band instead of displacing
        // the player out of the pane (the operator's "pushes the video
        // from the view"), and the search input the operator reaches for
        // mid-reading never scrolls away. THE HEIGHT BUDGET (the one-list
        // design's rejected concern, now answered by composition): the
        // band caps at 55% of the workspace, and the player row is the
        // flexible member — the reading area keeps at least 45% at every
        // pane height, the chips/search rows are irreducible, and below
        // them the player row shrinks first (the widget's own pins keep
        // the transport visible at every height) with overflow_hidden as
        // the degenerate-clip backstop (the S1 discipline: visible
        // truncation, never corruption of a neighboring surface).
        // Pinned by follow_scroll_keeps_the_pinned_player_in_view.
        let player_row = match widget.clone() {
            Some(widget) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .min_w_0()
                .overflow_hidden()
                .child(widget)
                .into_any_element(),
            // Degradation surfaced, never silent: the transcript text
            // still renders without the player.
            None => div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    Label::new(SharedString::from(
                        "Playback unavailable — the transcript and editing controls remain available.",
                    ))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Error),
                )
                .into_any_element(),
        };
        let chips_row = self.render_transcript_chips_row(cx);
        let search_row = self.render_transcript_search_row(cx);
        let words_surface = self.transcript_surface == TranscriptSurface::Words;
        workspace = workspace.child(
            v_flex()
                .id("media-transcript-band")
                .debug_selector(|| "media-transcript-band".into())
                .max_h(gpui::relative(0.55))
                .overflow_hidden()
                .px_3()
                .pt_2()
                .gap_1()
                .child(player_row)
                .child(chips_row)
                .when(words_surface, |el| el.child(search_row)),
        );
        if let Some(edit) = pending_editor {
            workspace = workspace.child(v_flex().px_3().pt_3().child(Self::render_label_editor(
                &edit,
                &label_input_focus,
                cx,
            )));
        }
        if let Some((excerpt, include_label, strike_in_clip, correct_only)) = pending_popover {
            workspace =
                workspace.child(v_flex().px_3().pt_3().child(Self::render_selection_popover(
                    &excerpt,
                    include_label,
                    strike_in_clip,
                    correct_only,
                    &selection_popover_focus,
                    cx,
                )));
        }
        // S8: the right-click context menu — pinned above the list like
        // the selection popover, over the range captured when it opened.
        if let Some((start_word, end_word)) = self.context_menu {
            let excerpt = transcript_range_excerpt(state, start_word, end_word);
            let include_label = if self.reel_clips.iter().any(|clip| {
                clip.include && clip.start_word == start_word && clip.end_word == end_word
            }) {
                "Remove from reel"
            } else {
                "Include in reel"
            };
            workspace = workspace.child(v_flex().px_3().pt_3().child(Self::render_context_menu(
                &excerpt,
                include_label,
                &context_menu_focus,
                cx,
            )));
        }
        workspace = workspace.child(workspace_list);
        let inspector = self.inspector_open.then(|| self.render_inspector(cx));
        v_flex()
            .flex_1()
            .min_h_0()
            .child(Self::tab_purpose(
                "The recording's transcript in its asset workspace — select text to highlight and cut, compose the reel; the player stays bound to the recording.",
            ))
            .child(header)
            .when_some(toolbar, |el, toolbar| el.child(toolbar))
            .child(workspace)
            .when_some(inspector, |el, pane| el.child(pane))
            .into_any_element()
    }

    /// One workspace list item (S3d): a fixed header row, one body row of
    /// the active surface (a word block or a visual-transcript event), or
    /// one of the fixed tail sections — highlights, cuts, reel actions on
    /// the word surface; the visual-transcript authoring section on the
    /// events surface.
    pub(in crate::media_viewer) fn render_workspace_list_item(
        &self,
        ix: usize,
        blocks: &[PaneBlock],
        events: &[PaneEventRow],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if ix < WORKSPACE_HEADER_ITEMS {
            return self.render_workspace_header_item(ix, cx);
        }
        let body_ix = ix - WORKSPACE_HEADER_ITEMS;
        match self.transcript_surface {
            TranscriptSurface::Words => {
                if let Some(block) = blocks.get(body_ix) {
                    return div()
                        .pb_2()
                        .child(self.render_workspace_block(block, body_ix, cx))
                        .into_any_element();
                }
                match body_ix - blocks.len() {
                    0 => self.render_workspace_highlights_section(cx),
                    1 => self.render_workspace_cuts_section(cx),
                    _ => self.render_workspace_reel_section(cx),
                }
            }
            TranscriptSurface::Events => {
                if let Some(row) = events.get(body_ix) {
                    return div()
                        .pb_1()
                        .child(self.render_workspace_event_row(row, body_ix, cx))
                        .into_any_element();
                }
                // A page shorter than the recording's total events carries
                // the truncation note as the list's bottom row — the count
                // the operator reads never silently claims completeness.
                let tail_ix = body_ix - events.len();
                if tail_ix == 0 && self.visual_events_truncated() {
                    return self.render_workspace_events_truncation_note();
                }
                self.render_workspace_redaction_section(cx)
            }
        }
    }

    /// The workspace list's fixed header items (the composed two-pane fix,
    /// 2026-11-07): the status row (the events surface's load state, or the
    /// words surface's alignment note) and the surface's section label —
    /// read-once status copy, content-like, scrolling with the text. The
    /// player, the chips, and the search input live in the PINNED
    /// interaction band above the list (render_transcript_workspace) —
    /// never virtualized away with the navigated detail.
    pub(in crate::media_viewer) fn render_workspace_header_item(
        &self,
        ix: usize,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = match ix {
            0 => {
                let Some(state) = self.transcript.as_ref() else {
                    return div().into_any_element();
                };
                // On the events surface this row carries the event log's
                // own load status — the named no_layers degradation and
                // load failures surface here, never silently (design §8).
                if self.transcript_surface == TranscriptSurface::Events {
                    return match &self.visual_events_request.state {
                        ResourceState::Loading => {
                            Label::new(SharedString::from("Loading visual transcript…"))
                                .size(LabelSize::XSmall)
                                .color(ui::Color::Muted)
                                .into_any_element()
                        }
                        ResourceState::Failed(error) => Label::new(SharedString::from(format!(
                            "Visual transcript unavailable — {error}"
                        )))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Error)
                        .into_any_element(),
                        _ => match self.visual_events.as_ref() {
                            Some(events) if events.status == "no_layers" => Label::new(
                                SharedString::from(events.note.clone().unwrap_or_else(|| {
                                    "No stored layers for this recording — author one (layers_store)."
                                    .to_string()
                                })),
                            )
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Muted)
                            .into_any_element(),
                            _ => div().into_any_element(),
                        },
                    };
                }
                match state.alignment.as_str() {
                    "re_anchored" => Label::new(SharedString::from(
                        "Estimated timings — review existing ranges before creating a reel.",
                    ))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted)
                    .into_any_element(),
                    "unaligned" => Label::new(SharedString::from(
                        "Corrected text only — playback and timed selection are unavailable.",
                    ))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Error)
                    .into_any_element(),
                    "untimed" => Label::new(SharedString::from(
                        "Text-only transcript — playback and timed selection are unavailable.",
                    ))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Error)
                    .into_any_element(),
                    _ => div().into_any_element(),
                }
            }
            _ => {
                let Some(state) = self.transcript.as_ref() else {
                    return div().into_any_element();
                };
                // The section label names the active reading surface: the
                // word pane's review note, or the event log's counts and
                // kinds.
                if self.transcript_surface == TranscriptSurface::Events {
                    let mut row = v_flex();
                    row = row.child(Self::section_label("Visual transcript"));
                    if let Some(events) = self.visual_events.as_ref()
                        && events.status == "completed"
                    {
                        let kinds = events.kinds_present.join(", ");
                        row = row.child(
                            Label::new(SharedString::from(format!(
                                "{} events across: {}",
                                events.events.len(),
                                if kinds.is_empty() { "no kinds" } else { &kinds }
                            )))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Muted)
                            .mt_1(),
                        );
                    }
                    return div().pb_2().child(row).into_any_element();
                }
                let mut row = v_flex();
                row = row.child(Self::section_label("Transcript"));
                // Review flags (task 1a): the derived marker rides the
                // payload; the pane renders it, never re-derives (D5).
                let review = state
                    .review
                    .as_ref()
                    .filter(|_| matches!(state.alignment.as_str(), "original" | "aligned"));
                if let Some(note) = review.and_then(|review| review.note.as_deref()) {
                    row = row.child(
                        Label::new(SharedString::from(format!("Review: {note}")))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Muted)
                            .mt_1(),
                    );
                }
                row.into_any_element()
            }
        };
        div().pb_2().child(row).into_any_element()
    }

    /// The surface and mode chips (the pinned interaction band): the
    /// Words/Events reading-surface toggle, the Select-text mode toggle,
    /// and the Follow toggle (words surface only). Previously list item
    /// 1 of the one-list design; pinned with the player and the search
    /// input so mid-reading affordances never scroll away with the text
    /// (the composed two-pane fix, 2026-11-07).
    pub(in crate::media_viewer) fn render_transcript_chips_row(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selection_mode = self.selection_mode;
        let following = self.follow_viewport;
        let surface = self.transcript_surface;
        // The reading-surface toggle (operator refinement
        // 2026-10-30): word-transcript pane ⇄ visual-transcript
        // event log — parallel annotations over the same recording;
        // the active surface renders Default, the other Muted.
        let words_chip = div()
            .id("media-transcript-surface-words")
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from("Words"))
                    .size(LabelSize::XSmall)
                    .color(if surface == TranscriptSurface::Words {
                        ui::Color::Default
                    } else {
                        ui::Color::Muted
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_transcript_surface(TranscriptSurface::Words, cx);
            }));
        let events_chip = div()
            .id("media-transcript-surface-events")
            .debug_selector(|| "media-transcript-surface-events".into())
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from("Events"))
                    .size(LabelSize::XSmall)
                    .color(if surface == TranscriptSurface::Events {
                        ui::Color::Default
                    } else {
                        ui::Color::Muted
                    }),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_transcript_surface(TranscriptSurface::Events, cx);
            }));
        // S4 part-2: the select-range mode toggle — an explicit mode
        // beats every-click-seek plus accidental creation. The same
        // mode serves both surfaces: word ranges on the word surface,
        // event spans on the events surface.
        let select_chip = div()
            .id("media-transcript-select-mode")
            .debug_selector(|| "media-transcript-select-mode".into())
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from(if selection_mode {
                    "Finish selection"
                } else if surface == TranscriptSurface::Events {
                    "Select span"
                } else {
                    "Select text"
                }))
                .size(LabelSize::XSmall)
                .color(if selection_mode {
                    ui::Color::Default
                } else {
                    ui::Color::Muted
                }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.selection_mode = !this.selection_mode;
                this.selection_anchor = None;
                // Toggling the mode abandons any open label editor —
                // it is the tail of a selection this toggle ends —
                // and any pending event span (the same rule on the
                // events surface).
                this.highlight_edit = None;
                this.event_selection_anchor = None;
                this.event_selection_span = None;
                this.status = Some(if this.selection_mode {
                    if surface == TranscriptSurface::Events {
                        "Select mode on — click the first event of the span.".into()
                    } else {
                        "Select mode on — click the first word of the range.".into()
                    }
                } else {
                    "Select mode off — clicks seek playback.".into()
                });
                cx.notify();
            }));
        let mut chips = h_flex().items_center().flex_wrap().gap_2();
        chips = chips
            .child(words_chip)
            .child(events_chip)
            .child(select_chip);
        // The Follow toggle (S3d): viewport tracking is on by
        // default; a manual scroll suspends it and this affordance
        // re-enables it. A word-surface affordance — the mark and
        // reveal target word blocks.
        if surface == TranscriptSurface::Words {
            let follow_chip = div()
                .id("media-transcript-follow-toggle")
                .debug_selector(|| "media-transcript-follow-toggle".into())
                .cursor_pointer()
                .flex()
                .flex_wrap()
                .gap_2()
                .hover(|el| el.bg(cx.theme().colors().element_hover))
                .child(
                    Label::new(SharedString::from(if following {
                        "Following"
                    } else {
                        "Follow"
                    }))
                    .size(LabelSize::XSmall)
                    .color(if following {
                        ui::Color::Muted
                    } else {
                        ui::Color::Default
                    }),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_follow_viewport(cx);
                }));
            chips = chips.child(follow_chip);
        }
        chips.into_any_element()
    }

    /// The in-transcript search row (S3): the lexical input with its live
    /// count, pinned in the interaction band on the words surface only
    /// (the events log has its own reading model). Previously list item 2
    /// of the one-list design, which kept a placeholder row on the events
    /// surface for reading-position stability — pinning removes that
    /// hack: the row is never a list item, and the operator reaches for
    /// the search mid-reading, where the one-list design had already
    /// scrolled it away.
    pub(in crate::media_viewer) fn render_transcript_search_row(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(focus) = self.transcript_search_focus.clone() {
            let search = &self.transcript_search;
            let typed = search.query.text();
            let cursor = search.query.cursor();
            let before: String = typed.chars().take(cursor).collect();
            let after: String = typed.chars().skip(cursor).collect();
            let mut input = div()
                .id("media-transcript-search-input")
                .track_focus(&focus)
                .flex()
                .items_center()
                .min_w_0()
                .w(px(160.))
                .overflow_hidden()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().colors().border)
                .px_1()
                .debug_selector(|| "media-transcript-search-input".into())
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _window, cx| {
                    let keystroke = &event.keystroke;
                    if (keystroke.modifiers.control || keystroke.modifiers.platform)
                        && keystroke.key == "v"
                    {
                        this.paste_into_transcript_search(cx);
                    } else {
                        this.handle_transcript_search_key(keystroke, cx);
                    }
                    cx.stop_propagation();
                }))
                .on_click({
                    let focus = focus.clone();
                    cx.listener(move |_, _, window, cx| {
                        window.focus(&focus, cx);
                    })
                });
            if typed.is_empty() {
                input = input.child(
                    Label::new(SharedString::from("Search transcript"))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Muted),
                );
            } else {
                input = input
                    .child(
                        Label::new(SharedString::from(before))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .child(
                        div()
                            .id("media-transcript-search-caret")
                            .w(px(1.))
                            .h(px(12.))
                            .bg(cx.theme().colors().text),
                    )
                    .child(
                        Label::new(SharedString::from(after))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    );
            }
            let has_words = self
                .transcript
                .as_ref()
                .is_some_and(|state| state.words.is_some());
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(input)
                .when_some(
                    transcript_search_status(&self.transcript_search, has_words),
                    |row, status| {
                        row.child(
                            div()
                                .id("media-transcript-search-status")
                                .debug_selector(|| "media-transcript-search-status".into())
                                .child(
                                    Label::new(SharedString::from(status))
                                        .size(LabelSize::XSmall)
                                        .color(ui::Color::Muted),
                                ),
                        )
                    },
                )
                .into_any_element()
        } else {
            // Unreachable in practice — the workspace render creates
            // the handle before the list renders — but a render path
            // never unwraps.
            div().into_any_element()
        }
    }

    /// One transcript block as a workspace list item (S3a/S3b/S3c):
    /// speaker label, per-block review marker, interactive text with word
    /// click-to-seek ranges, highlight and strike overlays, and the
    /// follow-along mark. The marked block carries the layout-test
    /// selector (S3d).
    pub(in crate::media_viewer) fn render_workspace_block(
        &self,
        block: &PaneBlock,
        block_index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.transcript.as_ref() else {
            return div().into_any_element();
        };
        let current_word = self.current_word;
        let selection_anchor = self.selection_anchor;
        let highlight_style = HighlightStyle {
            background_color: Some(cx.theme().colors().element_active),
            ..Default::default()
        };
        // R2: struck words render line-through.
        let strike_style = HighlightStyle {
            strikethrough: Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(cx.theme().colors().text),
            }),
            ..Default::default()
        };
        let review = state
            .review
            .as_ref()
            .filter(|_| matches!(state.alignment.as_str(), "original" | "aligned"));
        let per_block_no_confidence = review.is_some_and(|review| review.note.is_none());
        let mut section = v_flex();
        if let Some(speaker) = &block.speaker {
            section = section.child(
                Label::new(SharedString::from(speaker.clone()))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted)
                    .mt_1(),
            );
        }
        if let Some(flag) = review.and_then(|review| review.blocks.get(block_index)) {
            let marker = match flag.status {
                PaneReviewStatus::Flagged => Some("Review suggested".to_string()),
                PaneReviewStatus::NoConfidenceRecorded if per_block_no_confidence => {
                    Some("Review unavailable".to_string())
                }
                _ => None,
            };
            if let Some(marker) = marker {
                section = section.child(
                    Label::new(SharedString::from(marker))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Muted)
                        .mt_1(),
                );
            }
        }
        if block.word_char_ranges.is_empty() {
            // Text-only view: no word map, no interaction — a wrapping
            // StyledText (a single-line Label would overflow the same
            // way the interactive blocks did).
            return section
                .child(div().min_w_0().child(StyledText::new(block.text.clone())))
                .into_any_element();
        }
        let mut highlights = Vec::new();
        if let Some(current) = current_word
            && let Some(local) = block
                .word_starts
                .iter()
                .position(|(index, _)| *index == current)
        {
            highlights.push((block.word_char_ranges[local].clone(), highlight_style));
        }
        // The pending selection's anchor carries the same mark.
        if let Some(anchor) = selection_anchor
            && let Some(local) = block
                .word_starts
                .iter()
                .position(|(index, _)| *index == anchor)
        {
            highlights.push((block.word_char_ranges[local].clone(), highlight_style));
        }
        // The in-progress drag's anchor and release-target words carry
        // the same mark (S2): live feedback for the press-and-release
        // selection — the target mark vanishes over word gaps, showing
        // why a release there selects nothing.
        let drag_anchor = self.word_drag_anchor;
        let drag_target = self.drag_last_word.filter(|_| drag_anchor.is_some());
        for drag_mark in [drag_anchor, drag_target] {
            if let Some(word) = drag_mark
                && let Some(local) = block
                    .word_starts
                    .iter()
                    .position(|(index, _)| *index == word)
            {
                highlights.push((block.word_char_ranges[local].clone(), highlight_style));
            }
        }
        // Highlight overlays (S4): researcher/model ranges painted in
        // deterministic label colors — only on index-identical views
        // (D5: the panel never re-implements the server's projection).
        // Strike marks (R2): struck words render line-through under the
        // same gate.
        if matches!(state.alignment.as_str(), "original" | "aligned") {
            for highlight in &state.highlights {
                if let Some(range) =
                    block_word_char_range(block, highlight.start_word, highlight.end_word)
                {
                    highlights.push((
                        range,
                        HighlightStyle {
                            background_color: Some(highlight_label_color(&highlight.label)),
                            ..Default::default()
                        },
                    ));
                }
            }
            for strike in &state.strikes {
                if let Some(range) =
                    block_word_char_range(block, strike.start_word, strike.end_word)
                {
                    highlights.push((range, strike_style));
                }
            }
        }
        // S3: search matches paint after the researcher overlays so a match
        // stays visible inside a highlight, and the field-wise composition
        // keeps a struck match's line-through; the current match paints over
        // the plain match. Marks render on every words view — the search is
        // working-view-local, never source-mapped.
        let search_match_style = HighlightStyle {
            background_color: Some(cx.theme().colors().element_hover),
            ..Default::default()
        };
        let search_current_style = HighlightStyle {
            background_color: Some(cx.theme().colors().element_active),
            ..Default::default()
        };
        for (index, (start_word, end_word)) in self.transcript_search.matches.iter().enumerate() {
            if let Some(range) = block_word_char_range(block, *start_word, *end_word) {
                let style = if index == self.transcript_search.current {
                    search_current_style
                } else {
                    search_match_style
                };
                highlights.push((range, style));
            }
        }
        let word_starts = block.word_starts.clone();
        let entity = cx.entity().downgrade();
        // S2: exact hover tracking for the press-and-release selection —
        // map the hovered character to its word; characters outside the
        // word ranges (gaps) read as None so a release there cancels the
        // pending drag instead of selecting from a stale position. The
        // state tracks always (the press needs the current word); the
        // repaint fires only while a drag is pending.
        let hover_entity = entity.clone();
        let hover_ranges = block.word_char_ranges.clone();
        let hover_word_starts = word_starts.clone();
        let interactive = InteractiveText::new(
            SharedString::from(format!("media-transcript-paragraph-{block_index}")),
            StyledText::new(block.text.clone())
                .with_highlights(resolved_highlight_runs(highlights)),
        )
        .on_hover(move |hovered, _event, _window, cx| {
            let hovered_word = hovered.and_then(|char_ix| {
                hover_ranges
                    .iter()
                    .position(|range| range.contains(&char_ix))
                    .and_then(|local| global_word_at(&hover_word_starts, local))
            });
            hover_entity
                .update(cx, |viewer, cx| {
                    if viewer.drag_last_word != hovered_word {
                        viewer.drag_last_word = hovered_word;
                        if viewer.word_drag_anchor.is_some() {
                            cx.notify();
                        }
                    }
                })
                .ok();
        })
        .on_click(
            block.word_char_ranges.clone(),
            move |range_index, window, cx| {
                if let Some((global_word, start_ms)) = word_starts.get(range_index) {
                    entity
                        .update(cx, |viewer, cx| {
                            viewer.word_clicked(*global_word, *start_ms, window, cx)
                        })
                        .ok();
                }
            },
        );
        // Block layout (NOT flex): the text element wraps only when it
        // receives a definite width — a flex row lets the paragraph be
        // probed at max-content and laid out as one overflowing line
        // (operator report 2026-10-26). min_w_0 + block gives the pane
        // width down the chain.
        let container = div()
            .id(SharedString::from(format!(
                "media-transcript-block-{block_index}"
            )))
            .debug_selector(|| format!("media-transcript-block-{block_index}"))
            .min_w_0();
        let marked = current_word
            .is_some_and(|word| block.word_starts.iter().any(|(index, _)| *index == word));
        let container = if marked {
            container
                // Test-support hook (S3d): the follow-along visibility
                // test locates the marked block through this selector
                // (noop in release).
                .debug_selector(|| "media-transcript-marked-block".into())
        } else if block_index == 0 {
            container
                // Test-support hook: exposes this element's laid-out
                // bounds to layout ground-truth tests (noop in release).
                .debug_selector(|| "media-transcript-paragraph".into())
        } else {
            container
        };
        section
            .child(container.child(interactive))
            .into_any_element()
    }

    /// The highlights tail section (S4): labeled selection rows — seek,
    /// reel-inclusion toggle, rename, delete — on index-identical views.
    pub(in crate::media_viewer) fn render_workspace_highlights_section(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.transcript.as_ref() else {
            return div().into_any_element();
        };
        if state.highlights.is_empty() {
            return div().into_any_element();
        }
        let index_identical = matches!(state.alignment.as_str(), "original" | "aligned");
        let mut section = v_flex().gap_2();
        section = section.child(Self::section_label("Highlights"));
        if !index_identical {
            section = section.child(
                Label::new(SharedString::from(
                    "Timed navigation and text overlays are unavailable for this view.",
                ))
                .size(LabelSize::XSmall)
                .color(ui::Color::Muted),
            );
        }
        for (row_index, highlight) in state.highlights.iter().enumerate() {
            let row = if index_identical {
                format!(
                    "{} — {}",
                    highlight.label,
                    transcript_range_excerpt(state, highlight.start_word, highlight.end_word)
                )
            } else {
                highlight.label.clone()
            };
            let start_ms = if index_identical {
                state
                    .words
                    .as_deref()
                    .and_then(|words| words.get(highlight.start_word))
                    .map(|word| word.start_ms)
            } else {
                None
            };
            let row_element = div()
                .id(SharedString::from(format!(
                    "media-transcript-highlight-row-{row_index}"
                )))
                .cursor_pointer()
                .flex()
                .flex_wrap()
                .gap_2()
                .hover(|el| el.bg(cx.theme().colors().element_hover))
                .child(
                    Label::new(SharedString::from(row))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Default),
                );
            if let Some(start_ms) = start_ms {
                section =
                    section.child(row_element.on_click(cx.listener(move |this, _, _, cx| {
                        this.seek_workspace_transcript(start_ms, cx);
                    })));
            } else {
                section = section.child(row_element);
            }
            if highlight.researcher_supplied {
                let annotation_id = highlight.annotation_id.clone();
                let (start_word, end_word) = (highlight.start_word, highlight.end_word);
                // S6: membership reads the clip's include flag — the ONE
                // source of truth. Safe on re_anchored views too: the flag
                // keys the stored highlight's own source anchors, never a
                // working selection.
                let included = self.reel_clips.iter().any(|clip| {
                    clip.annotation_id == annotation_id
                        && clip.start_word == start_word
                        && clip.end_word == end_word
                        && clip.include
                });
                let include_toggle = div()
                    .id(SharedString::from(format!(
                        "media-transcript-reel-toggle-{annotation_id}"
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from(if included {
                            "Included in reel"
                        } else {
                            "Add to reel"
                        }))
                        .size(LabelSize::XSmall)
                        .color(if included {
                            ui::Color::Default
                        } else {
                            ui::Color::Muted
                        }),
                    )
                    .on_click({
                        let toggle_annotation_id = annotation_id.clone();
                        cx.listener(move |this, _, _, cx| {
                            this.toggle_reel_clip_include(
                                &toggle_annotation_id,
                                start_word,
                                end_word,
                                cx,
                            );
                        })
                    });
                let edit = HighlightEdit {
                    kind: HighlightEditKind::Rename {
                        annotation_id: highlight.annotation_id.clone(),
                        start_word: highlight.start_word,
                        end_word: highlight.end_word,
                        note: highlight.note.clone(),
                    },
                    buffer: LabelBuffer::from_str(highlight.label.as_str()),
                };
                let rename = div()
                    .id(SharedString::from(format!(
                        "media-transcript-highlight-rename-{}",
                        highlight.annotation_id
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from("Rename"))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_label_editor(edit.clone(), window, cx);
                    }));
                let delete = div()
                    .id(SharedString::from(format!(
                        "media-transcript-highlight-delete-{annotation_id}"
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from("Delete"))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Error),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_workspace_annotation(annotation_id.clone(), "Highlight", cx);
                    }));
                section = section.child(
                    h_flex()
                        .flex_wrap()
                        .gap_3()
                        .child(include_toggle)
                        .child(rename)
                        .child(delete),
                );
            }
        }
        let transcript_id_wa = state.transcript_id.clone();
        let transcript_id_vtt = state.transcript_id.clone();
        section = section.child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .child(
                    div()
                        .id("media-transcript-export-web-annotation")
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(
                            Label::new(SharedString::from("Export Web Annotation"))
                                .size(LabelSize::XSmall)
                                .color(ui::Color::Default),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.export_transcript(
                                transcript_id_wa.clone(),
                                "web_annotation",
                                None,
                                cx,
                            );
                        })),
                )
                .child(
                    div()
                        .id("media-transcript-export-webvtt")
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(
                            Label::new(SharedString::from("Export WebVTT"))
                                .size(LabelSize::XSmall)
                                .color(ui::Color::Default),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.export_transcript(transcript_id_vtt.clone(), "webvtt", None, cx);
                        })),
                ),
        );
        if let Some(exported) = self
            .export_result
            .as_ref()
            .filter(|res| matches!(res.format.as_str(), "web_annotation" | "webvtt"))
        {
            section = section.child(
                Label::new(SharedString::from(format!(
                    "Exported ({}) → {}",
                    exported.format, exported.output_path
                )))
                .size(LabelSize::XSmall)
                .color(ui::Color::Muted),
            );
        }
        section.into_any_element()
    }

    /// The cuts tail section (R2): struck ranges with seek and Restore.
    pub(in crate::media_viewer) fn render_workspace_cuts_section(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.transcript.as_ref() else {
            return div().into_any_element();
        };
        if state.strikes.is_empty() {
            return div().into_any_element();
        }
        let index_identical = matches!(state.alignment.as_str(), "original" | "aligned");
        let mut section = v_flex().gap_2();
        section = section.child(Self::section_label("Cuts"));
        if !index_identical {
            section = section.child(
                Label::new(SharedString::from(
                    "Timed navigation and line-through overlays are unavailable for this view.",
                ))
                .size(LabelSize::XSmall)
                .color(ui::Color::Muted),
            );
        }
        for strike in &state.strikes {
            let row = if index_identical {
                transcript_range_excerpt(state, strike.start_word, strike.end_word)
            } else {
                "Cut selection".to_string()
            };
            let start_ms = if index_identical {
                state
                    .words
                    .as_deref()
                    .and_then(|words| words.get(strike.start_word))
                    .map(|word| word.start_ms)
            } else {
                None
            };
            let row_element = div()
                .id(SharedString::from(format!(
                    "media-transcript-strike-row-{}",
                    strike.annotation_id
                )))
                .cursor_pointer()
                .flex()
                .flex_wrap()
                .gap_2()
                .hover(|el| el.bg(cx.theme().colors().element_hover))
                .child(
                    Label::new(SharedString::from(row))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Default),
                );
            if let Some(start_ms) = start_ms {
                section =
                    section.child(row_element.on_click(cx.listener(move |this, _, _, cx| {
                        this.seek_workspace_transcript(start_ms, cx);
                    })));
            } else {
                section = section.child(row_element);
            }
            let annotation_id = strike.annotation_id.clone();
            section = section.child(
                div()
                    .id(SharedString::from(format!(
                        "media-transcript-strike-delete-{annotation_id}"
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from("Restore"))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_workspace_annotation(annotation_id.clone(), "Strike", cx);
                    })),
            );
        }
        section.into_any_element()
    }

    /// The reel tail section (S5/S6): the reel composer's surface — the
    /// ordered clip list with per-clip reorder, include toggle, duration
    /// readout, and in-reel strikes with their Restore — plus the preview
    /// toggle (player-local, no admission) and the plain-language compose
    /// actions. Visible only when their inputs exist.
    pub(in crate::media_viewer) fn render_workspace_reel_section(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.transcript.as_ref() else {
            return div().into_any_element();
        };
        let any_researcher_highlight = state
            .highlights
            .iter()
            .any(|highlight| highlight.researcher_supplied);
        let affordances = [
            (ReelComposeMode::Assemble, any_researcher_highlight),
            (ReelComposeMode::Reduce, !state.strikes.is_empty()),
            (
                ReelComposeMode::Mixed,
                any_researcher_highlight && !state.strikes.is_empty(),
            ),
        ];
        let any_included_clip = self.reel_clips.iter().any(|clip| clip.include);
        let mut section = v_flex().gap_2();
        if affordances.iter().any(|(_, visible)| *visible)
            || !self.reel_clips.is_empty()
            || any_included_clip
        {
            section = section.child(Self::section_label("Compose a reel"));
        }
        // The composed clip list (S6): order, inclusion, and in-reel strikes,
        // editable in place. Clip rows carry the composed position, label,
        // word range, and duration (the baked span total over the source
        // bundle words); the ↑/↓ buttons reorder, the include toggle flips
        // membership, and each in-reel strike restores individually.
        let clip_count = self.reel_clips.len();
        for (clip_index, clip) in self.reel_clips.iter().enumerate() {
            let row = format!(
                "{}. {} — words {}–{}",
                clip_index + 1,
                clip.label,
                clip.start_word,
                clip.end_word,
            );
            let duration = reel_clip_duration_ms(state, clip);
            let mut row_element = div()
                .id(SharedString::from(format!(
                    "media-transcript-reel-clip-{clip_index}"
                )))
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Label::new(SharedString::from(row))
                        .size(LabelSize::XSmall)
                        .color(if clip.include {
                            ui::Color::Default
                        } else {
                            ui::Color::Muted
                        }),
                );
            if let Some(duration_ms) = duration {
                row_element = row_element.child(
                    Label::new(SharedString::from(format!(
                        "{:.1}s",
                        duration_ms as f64 / 1000.0
                    )))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
                );
            }
            section = section.child(row_element);

            let mut controls = div()
                .id(SharedString::from(format!(
                    "media-transcript-reel-clip-controls-{clip_index}"
                )))
                .flex()
                .flex_wrap()
                .gap_2();
            if clip_index > 0 {
                controls = controls.child(
                    div()
                        .id(SharedString::from(format!(
                            "media-transcript-reel-clip-up-{clip_index}"
                        )))
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(
                            Label::new(SharedString::from("↑"))
                                .size(LabelSize::XSmall)
                                .color(ui::Color::Default),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.move_reel_clip(clip_index, true, cx);
                        })),
                );
            }
            if clip_index + 1 < clip_count {
                controls = controls.child(
                    div()
                        .id(SharedString::from(format!(
                            "media-transcript-reel-clip-down-{clip_index}"
                        )))
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(
                            Label::new(SharedString::from("↓"))
                                .size(LabelSize::XSmall)
                                .color(ui::Color::Default),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.move_reel_clip(clip_index, false, cx);
                        })),
                );
            }
            let annotation_id = clip.annotation_id.clone();
            let (start_word, end_word) = (clip.start_word, clip.end_word);
            controls = controls.child(
                div()
                    .id(SharedString::from(format!(
                        "media-transcript-reel-toggle-{annotation_id}"
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from(if clip.include {
                            "Included in reel"
                        } else {
                            "Add to reel"
                        }))
                        .size(LabelSize::XSmall)
                        .color(if clip.include {
                            ui::Color::Default
                        } else {
                            ui::Color::Muted
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_reel_clip_include(&annotation_id, start_word, end_word, cx);
                    })),
            );
            section = section.child(controls);

            for (strike_index, (strike_start, strike_end)) in clip.strikes.iter().enumerate() {
                section = section.child(
                    div()
                        .id(SharedString::from(format!(
                            "media-transcript-reel-clip-strike-{clip_index}-{strike_index}"
                        )))
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Label::new(SharedString::from(format!(
                                "Struck words {strike_start}–{strike_end}"
                            )))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Error),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "media-transcript-reel-clip-restore-{clip_index}-{strike_index}"
                                )))
                                .cursor_pointer()
                                .hover(|el| el.bg(cx.theme().colors().element_hover))
                                .child(
                                    Label::new(SharedString::from("Restore"))
                                        .size(LabelSize::XSmall)
                                        .color(ui::Color::Default),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_reel_clip_strike(clip_index, strike_index, cx);
                                })),
                        ),
                );
            }
        }
        // The preview toggle (S6): player-local — the seek paths' class, no
        // admission. The auto-seek chain plays the composed spans on the
        // shared player without rendering.
        if any_included_clip {
            let previewing = self.reel_preview.is_some();
            section = section.child(
                div()
                    .id("media-transcript-reel-preview-toggle")
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from(if previewing {
                            "Stop preview"
                        } else {
                            "Preview reel"
                        }))
                        .size(LabelSize::XSmall)
                        .color(if previewing {
                            ui::Color::Error
                        } else {
                            ui::Color::Default
                        }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_reel_preview(cx);
                    })),
            );
        }
        for (mode, visible) in affordances {
            if !visible {
                continue;
            }
            section = section.child(
                div()
                    .id(SharedString::from(format!(
                        "media-transcript-compose-reel-{}",
                        mode.key()
                    )))
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from(mode.label()))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.compose_workspace_reel(mode, cx);
                    })),
            );
        }
        if affordances.iter().any(|(_, visible)| *visible)
            || !self.reel_clips.is_empty()
            || any_included_clip
        {
            let transcript_id_otio = state.transcript_id.clone();
            section = section.child(
                div()
                    .id("media-transcript-export-otio")
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from("Export OTIO"))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export_transcript(transcript_id_otio.clone(), "otio", None, cx);
                    })),
            );
            if let Some(exported) = self
                .export_result
                .as_ref()
                .filter(|res| res.format == "otio")
            {
                section = section.child(
                    Label::new(SharedString::from(format!(
                        "Exported (otio) → {}",
                        exported.output_path
                    )))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
                );
            }
        }
        section.into_any_element()
    }

    /// One visual-transcript event row (S5): kind, source-PTS range,
    /// searchable text, and the provenance model — the row seeks playback
    /// to its start on click (the word pane's click-to-seek discipline,
    /// criterion 1). Box-carrying rows carry the Target arm chip (criterion
    /// 3's "select target"); the anchored row and rows inside the pending
    /// span highlight.
    pub(in crate::media_viewer) fn render_workspace_event_row(
        &self,
        row: &PaneEventRow,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let time = match row.end_sec {
            Some(end) => format!("{:.1}s–{:.1}s", row.start_sec, end),
            None => format!("{:.1}s", row.start_sec),
        };
        let anchored = self.event_selection_anchor == Some(index);
        let in_span = self
            .event_selection_span
            .is_some_and(|(start, end)| row.start_sec < end && row.end_or_start() > start);
        let row_id = SharedString::from(format!("media-event-row-{index}"));
        let mut element = div()
            .id(row_id)
            .debug_selector(move || format!("media-event-row-{index}"))
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .when(anchored || in_span, |el| {
                el.bg(cx.theme().colors().element_hover)
            })
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from(row.kind.clone()))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
            )
            .child(
                Label::new(SharedString::from(time))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
            )
            .child(
                Label::new(SharedString::from(row.searchable_text.clone()))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Default),
            )
            .child(
                Label::new(SharedString::from(format!("· {}", row.model)))
                    .size(LabelSize::XSmall)
                    .color(if row.model == "user" {
                        ui::Color::Default
                    } else {
                        ui::Color::Muted
                    }),
            );
        // The S1 refinement's read-time corroboration badges: the sensory
        // streams that confirm this event (the door slam "heard" AND
        // "seen" renders both). Derived server-side at read time; a
        // human-confirmed corroboration can be authored as a researcher
        // item.
        for badge in &row.evidence {
            element = element.child(
                Label::new(SharedString::from(format!("· {}", badge)))
                    .size(LabelSize::XSmall)
                    .color(if badge == "authored" {
                        ui::Color::Muted
                    } else {
                        ui::Color::Accent
                    }),
            );
        }
        // The redaction target arm: only rows carrying a normalized box
        // (machine object tags — the tier-1 spatial source). Arming stops
        // propagation so the click does not also seek.
        if let Some(_box_norm) = row.box_norm {
            let armed = self
                .redaction_target
                .as_ref()
                .is_some_and(|target| target.source_ref == row.source_ref());
            let target_chip = div()
                .id(SharedString::from(format!("media-event-target-{index}")))
                .cursor_pointer()
                .flex()
                .flex_wrap()
                .gap_2()
                .hover(|el| el.bg(cx.theme().colors().element_active))
                .child(
                    Label::new(SharedString::from(if armed {
                        "◎ Target"
                    } else {
                        "Target"
                    }))
                    .size(LabelSize::XSmall)
                    .color(if armed {
                        ui::Color::Default
                    } else {
                        ui::Color::Muted
                    }),
                )
                .on_click(cx.listener(move |this, _event, _window, cx| {
                    cx.stop_propagation();
                    this.arm_redaction_target(index, cx);
                }));
            element = element.child(target_chip);
        }
        let start_sec = row.start_sec;
        element
            .on_click(cx.listener(move |this, _event, _window, cx| {
                this.event_clicked(index, start_sec, cx);
            }))
            .into_any_element()
    }

    /// Whether the loaded event log is a truncated page: the server pages
    /// `layers_transcript` (the panel requests `MAX_LAYERS_TRANSCRIPT_LIMIT`),
    /// so a longer recording's log reads as a prefix of its total.
    pub(in crate::media_viewer) fn visual_events_truncated(&self) -> bool {
        self.visual_events
            .as_ref()
            .is_some_and(VisualEventsState::truncated)
    }

    /// The truncation note at the bottom of the event list: a page
    /// shorter than the recording's total names what it omits — page vs
    /// total, never a bare count that silently claims completeness.
    pub(in crate::media_viewer) fn render_workspace_events_truncation_note(&self) -> AnyElement {
        let Some(state) = self.visual_events.as_ref() else {
            return div().into_any_element();
        };
        div()
            .pb_2()
            .debug_selector(|| "media-events-truncation-note".into())
            .child(
                Label::new(SharedString::from(state.truncation_note()))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
            )
            .into_any_element()
    }

    /// The events surface's tail section (S5): the pending span, the
    /// select-to-author tag flow (criterion 2), the redaction dispatch
    /// (criterion 3 — armed target + effect + span → author the approved
    /// decision and render it), and the last render's review/lineage lines
    /// (S3's segments[] + applied_items[]).
    pub(in crate::media_viewer) fn render_workspace_redaction_section(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut section = v_flex()
            .gap_2()
            .debug_selector(|| "media-events-authoring-section".into());
        section = section.child(Self::section_label("Visual-transcript actions"));
        // The pending span: what both authoring flows consume.
        match self.event_selection_span {
            Some((start, end)) => {
                let span_label = Label::new(SharedString::from(format!(
                    "Selected span: {start:.1}s–{end:.1}s"
                )))
                .size(LabelSize::XSmall)
                .color(ui::Color::Default);
                let tag_chip = div()
                    .id("media-event-tag-span")
                    .cursor_pointer()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .hover(|el| el.bg(cx.theme().colors().element_hover))
                    .child(
                        Label::new(SharedString::from("Tag span"))
                            .size(LabelSize::XSmall)
                            .color(ui::Color::Default),
                    )
                    .on_click(cx.listener(|this, _event, window, cx| {
                        this.open_event_span_tag_editor(window, cx);
                    }));
                section = section.child(
                    h_flex()
                        .items_center()
                        .flex_wrap()
                        .gap_2()
                        .child(span_label)
                        .child(tag_chip),
                );
            }
            None => {
                let hint = if self.selection_mode {
                    "Click two events to select a span."
                } else {
                    "Turn on Select span, then click two events to select a span."
                };
                section = section.child(
                    Label::new(SharedString::from(hint))
                        .size(LabelSize::XSmall)
                        .color(ui::Color::Muted),
                );
            }
        }
        // The redaction block: armed target, effect cycle, dispatch.
        let mut redaction = v_flex().gap_1();
        redaction = redaction.child(
            Label::new(SharedString::from("Redaction"))
                .size(LabelSize::XSmall)
                .color(ui::Color::Muted),
        );
        let target_line = match self.redaction_target.as_ref() {
            Some(target) => format!(
                "Target: {} (box {:.2},{:.2} {:.0}%×{:.0}%)",
                target.label,
                target.box_norm[0],
                target.box_norm[1],
                target.box_norm[2] * 100.0,
                target.box_norm[3] * 100.0
            ),
            None => "No target armed — click Target on an event with a box.".to_string(),
        };
        redaction = redaction.child(
            Label::new(SharedString::from(target_line))
                .size(LabelSize::XSmall)
                .color(if self.redaction_target.is_some() {
                    ui::Color::Default
                } else {
                    ui::Color::Muted
                }),
        );
        let effect = self.redaction_effect;
        let effect_chip = div()
            .id("media-event-redaction-effect")
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from(format!("Effect: {}", effect.as_str())))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Default),
            )
            .on_click(cx.listener(|this, _event, _window, cx| {
                this.redaction_effect = this.redaction_effect.next();
                cx.notify();
            }));
        let ready = self.redaction_target.is_some() && self.event_selection_span.is_some();
        let redact_chip = div()
            .id("media-event-redact-span")
            .cursor_pointer()
            .flex()
            .flex_wrap()
            .gap_2()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(SharedString::from("Redact span"))
                    .size(LabelSize::XSmall)
                    .color(if ready {
                        ui::Color::Error
                    } else {
                        ui::Color::Muted
                    }),
            )
            .on_click(cx.listener(|this, _event, _window, cx| {
                this.dispatch_redaction_render(cx);
            }));
        redaction = redaction.child(
            h_flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(effect_chip)
                .child(redact_chip),
        );
        section = section.child(redaction);
        // The last render's review/lineage lines (S3's result rendered for
        // review — criterion 3).
        if let Some(summary) = self.redaction_render.as_ref() {
            let mut render = v_flex().gap_1();
            render = render.child(
                Label::new(SharedString::from(format!(
                    "Last render — {} decision(s) · {} re-encoded · {} stream-copied · layer {}",
                    summary.decisions_rendered,
                    summary.reencoded_segments,
                    summary.stream_copied_segments,
                    summary.decision_layer_id
                )))
                .size(LabelSize::XSmall)
                .color(ui::Color::Muted),
            );
            for segment in &summary.segments {
                render = render.child(
                    Label::new(SharedString::from(format!(
                        "  {} {:.1}s–{:.1}s ({} item(s))",
                        segment.mode, segment.start_sec, segment.end_sec, segment.items
                    )))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
                );
            }
            for applied in &summary.applied {
                render = render.child(
                    Label::new(SharedString::from(format!(
                        "  {} {}×{} at {},{} over {:.1}s–{:.1}s",
                        applied.effect,
                        applied.pixel_w,
                        applied.pixel_h,
                        applied.pixel_x,
                        applied.pixel_y,
                        applied.local_start_sec,
                        applied.local_end_sec
                    )))
                    .size(LabelSize::XSmall)
                    .color(ui::Color::Muted),
                );
            }
            section = section.child(render);
        }
        section.into_any_element()
    }
}
