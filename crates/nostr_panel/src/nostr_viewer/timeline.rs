use super::*;

impl NostrViewer {
    /// One event as a card: the author's face and name, what the event
    /// is, the claimed time, the text it carries, and — for a reply — the
    /// note it answers, clickable to read that thread. Every line
    /// truncates: a long note must not push other notes off screen (the
    /// narrow-pane ruling of 2026-11-13).
    fn row(
        &self,
        ix: usize,
        row: &Row,
        indent: bool,
        names: &BTreeMap<String, AuthorProfile>,
        offset: UtcOffset,
        now: OffsetDateTime,
        tracker: &ContributionTracker,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = row.event.id.clone();
        let selected = self.selected.as_ref() == Some(&id);
        let profile = names.get(row.event.author.as_str());
        let author_text = profile
            .and_then(|profile| profile.name.clone())
            .unwrap_or_else(|| short_hex(&row.event.author));
        let nip05 = profile.and_then(|profile| profile.nip05.clone());
        let projection = tracker.projection(&row.event);
        let kind_text = projection
            .as_ref()
            .map(TrackerProjection::headline)
            .unwrap_or_else(|| what_it_is(&row.event));
        let supporting = projection
            .as_ref()
            .map(TrackerProjection::supporting_line)
            .unwrap_or_else(|| supporting_line(&row.event));
        let is_tracker = projection.is_some();
        let reply = reply_reference(&row.event, names);
        let quote = quote_reference(&row.event, names);
        let nutzap_payload = extract_nutzap_payload(&row.event);
        let nutzap_event_id = row.event.id.clone();
        let notification = row.label.clone();
        let thread_jump_id = if notification.is_some() {
            Some(
                answered_note(&row.event)
                    .0
                    .map(str::to_string)
                    .unwrap_or_else(|| row.event.id.clone()),
            )
        } else {
            None
        };
        let has_context = reply.is_some()
            || quote.is_some()
            || nutzap_payload.is_some()
            || row.parent_missing
            || row.is_focus
            || notification.is_some();
        let trailer = if row.event.served_by.is_empty() {
            format!("{} · the local archive", short_hex(&row.event.id))
        } else {
            format!(
                "{} · {}",
                short_hex(&row.event.id),
                row.event.served_by.join(", ")
            )
        };
        let show_inline_actions = row.event.kind == 1
            || row.event.kind == 1111
            || row.event.kind == 9_802
            || row.event.kind == 30_023;
        let inline_event_id = row.event.id.clone();
        let inline_author = row.event.author.clone();
        let inline_reply_target = if show_inline_actions {
            Some(ReplyContext::from_event(
                &row.event,
                profile
                    .and_then(|p| p.name.as_deref())
                    .map(|n| format!("@{}", display_text(n)))
                    .unwrap_or_else(|| short_hex(&row.event.author)),
            ))
        } else {
            None
        };
        let inline_liked = self
            .own_reactions
            .contains_key(&(row.event.id.clone(), "👍".to_string()));
        let inline_disliked = self
            .own_reactions
            .contains_key(&(row.event.id.clone(), "👎".to_string()));
        let inline_zapping = self.is_zap_open_for(&row.event.id, cx);
        let inline_busy = self.reaction_in_flight.as_deref() == Some(row.event.id.as_str());
        let inline_like_count = self
            .reactions
            .get(&row.event.id)
            .and_then(|m| m.get("👍"))
            .copied()
            .unwrap_or(0);
        let inline_zap_sats = self
            .zap_totals
            .get(&row.event.id)
            .map(|(_, sats)| *sats)
            .unwrap_or(0);
        let depth = if indent {
            row.depth.min(MAX_INDENT_LEVELS)
        } else {
            0
        };
        div()
            .id(SharedString::from(format!("nostr-row-{ix}")))
            .debug_selector(move || format!("nostr-row-{ix}"))
            .w_full()
            .cursor_pointer()
            .min_w_0()
            .pl(px(8. + 12. * depth as f32))
            .pr_2()
            .py_1()
            .rounded_sm()
            .map(|el| {
                if selected {
                    el.bg(cx.theme().colors().element_selected)
                } else {
                    el.hover(|el| el.bg(cx.theme().colors().element_hover))
                }
            })
            .cursor_pointer()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(avatar(&row.event.author))
                    .child(
                        div().min_w_0().flex_shrink(1.).child(
                            Label::new(display_text(&author_text))
                                .size(LabelSize::XSmall)
                                .color(Color::Default)
                                .truncate(),
                        ),
                    )
                    .when_some(nip05, |el, nip05| {
                        let verified_state = self.nip05_verified.get(&row.event.author).cloned();
                        let (badge_text, badge_color, tip) = match verified_state {
                            Some((true, _)) => (
                                format!("✓ {}", display_text(&nip05)),
                                Color::Success,
                                "NIP-05 verified against domain /.well-known/nostr.json".to_string(),
                            ),
                            Some((false, reason)) => (
                                format!("! {}", display_text(&nip05)),
                                Color::Warning,
                                format!("NIP-05 verification failed: {reason}"),
                            ),
                            None => (
                                display_text(&nip05).to_string(),
                                Color::Hint,
                                "NIP-05 address claimed by author (unverified — verify in detail … menu)"
                                    .to_string(),
                            ),
                        };
                        el.child(
                            div()
                                .id(("nostr-row-nip05", ix))
                                .min_w_0()
                                .flex_shrink(1.)
                                .rounded_full()
                                .px_1()
                                .border_1()
                                .border_color(cx.theme().colors().border_variant)
                                .tooltip(ui::Tooltip::text(tip))
                                .child(
                                    Label::new(badge_text)
                                        .size(LabelSize::XSmall)
                                        .color(badge_color)
                                        .truncate(),
                                ),
                        )
                    })
                    .child(
                        div().min_w_0().flex_shrink(1.).child(
                            Label::new(display_text(&kind_text))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        div().ml_auto().flex_shrink_0().child(
                            Label::new(relative_time_text(row.event.created_at, now, offset))
                                .size(LabelSize::XSmall)
                                .color(Color::Hint),
                        ),
                    ),
            )
            .when(!supporting.is_empty(), |el| {
                let label = Label::new(display_text(&supporting))
                    .size(LabelSize::Small)
                    .truncate();
                if is_tracker {
                    el.child(
                        div()
                            .debug_selector(move || format!("nostr-tracker-projection-{ix}"))
                            .child(label),
                    )
                } else {
                    el.child(label)
                }
            })
            .when_some(self.media_attachments.get(&id).cloned(), |el, meta| {
                let preview = self.media_previews.get(&id).cloned();
                el.child(self.media_block(ix, &id, preview, meta, cx))
            })
            .when(has_context, |el| {
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .flex_wrap()
                        .when_some(reply, |el, reply| el.child(self.reply_chip(ix, &reply, cx)))
                        .when_some(quote, |el, quote| {
                            let target_id = quote.event_id.clone();
                            el.child(
                                div()
                                    .id(("nostr-quote-chip", ix))
                                    .min_w_0()
                                    .cursor_pointer()
                                    .rounded_sm()
                                    .px_1()
                                    .border_1()
                                    .border_color(cx.theme().colors().border_variant)
                                    .hover(|style| style.bg(cx.theme().colors().element_hover))
                                    .tooltip(ui::Tooltip::text(
                                        "Open quoted note thread (NIP-10 q tag)",
                                    ))
                                    .child(
                                        Label::new(display_text(&quote.label))
                                            .size(LabelSize::XSmall)
                                            .color(Color::Accent)
                                            .truncate(),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.read_conversation(target_id.clone(), cx);
                                    })),
                            )
                        })
                        .when(row.parent_missing, |el| {
                            el.child(
                                Label::new("parent not found")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Warning)
                                    .truncate(),
                            )
                        })
                        .when(row.is_focus, |el| {
                            el.child(
                                Label::new("asked for")
                                    .size(LabelSize::XSmall)
                                    .color(Color::Hint)
                                    .truncate(),
                            )
                        })
                        .when_some(notification, |el, notification| {
                            el.child(
                                Label::new(display_text(&notification))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Default)
                                    .truncate(),
                            )
                        })
                        .when_some(thread_jump_id, |el, target_id| {
                            el.child(
                                ui::Button::new(("nostr-alert-open-thread", ix), "Open thread")
                                    .label_size(LabelSize::XSmall)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.read_conversation(target_id.clone(), cx);
                                    })),
                            )
                        })
                        .when_some(nutzap_payload, |el, payload| {
                            let ev_id = nutzap_event_id.clone();
                            el.child(
                                ui::Button::new(("nostr-redeem-nutzap", ix), "Redeem Nutzap")
                                    .style(ui::ButtonStyle::Filled)
                                    .label_size(LabelSize::XSmall)
                                    .tooltip(ui::Tooltip::text(
                                        "Redeem NIP-61 P2PK Cashu proofs into your local wallet",
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.redeem_nutzap(ev_id.clone(), payload.clone(), cx);
                                    })),
                            )
                        }),
                )
            })
            .when_some(
                self.reactions.get(&id).filter(|counts| !counts.is_empty()),
                |el, counts| {
                    el.child(
                        Label::new(display_text(&reactions_text(
                            counts,
                            self.reactions_clipped,
                        )))
                        .size(LabelSize::XSmall)
                        .color(Color::Hint)
                        .truncate(),
                    )
                },
            )
            .when_some(self.zap_totals.get(&id).copied(), |el, (count, sats)| {
                el.child(
                    Label::new(display_text(&zap_totals_text(count, sats)))
                        .size(LabelSize::XSmall)
                        .color(Color::Accent)
                        .truncate(),
                )
            })
            .when(show_inline_actions, |el| {
                let like_id = inline_event_id.clone();
                let like_author = inline_author.clone();
                let dislike_id = inline_event_id.clone();
                let dislike_author = inline_author.clone();
                let repost_id = inline_event_id.clone();
                let repost_author = inline_author.clone();
                let repost_kind = row.event.kind;
                let zap_id = inline_event_id.clone();
                let zap_author = inline_author.clone();
                let zap_label = inline_reply_target
                    .as_ref()
                    .map(|t| t.target_label.clone())
                    .unwrap_or_else(|| short_hex(&inline_author));
                let reply_target = inline_reply_target.clone();
                let like_text = if inline_like_count > 0 {
                    format!("👍 {inline_like_count}")
                } else {
                    "👍".to_string()
                };
                let zap_text = if inline_zap_sats > 0 {
                    format!("⚡ {inline_zap_sats}")
                } else {
                    "⚡ Zap".to_string()
                };
                el.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .pt_0p5()
                        .flex_wrap()
                        .child(
                            ui::Button::new(("nostr-row-like", ix), like_text)
                                .label_size(LabelSize::XSmall)
                                .toggle_state(inline_liked)
                                .disabled(inline_busy)
                                .tooltip(ui::Tooltip::text(if inline_liked {
                                    "Remove your NIP-25 like (kind:5 deletion)"
                                } else {
                                    "Like (NIP-25 kind:7 '+')"
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.send_reaction(
                                        like_id.clone(),
                                        like_author.clone(),
                                        "+".to_string(),
                                        cx,
                                    );
                                    this.maybe_trigger_auto_zap(
                                        like_id.clone(),
                                        like_author.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            ui::Button::new(("nostr-row-dislike", ix), "👎")
                                .label_size(LabelSize::XSmall)
                                .toggle_state(inline_disliked)
                                .disabled(inline_busy)
                                .tooltip(ui::Tooltip::text(if inline_disliked {
                                    "Remove your NIP-25 dislike (kind:5 deletion)"
                                } else {
                                    "Dislike (NIP-25 kind:7 '-')"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.send_reaction(
                                        dislike_id.clone(),
                                        dislike_author.clone(),
                                        "-".to_string(),
                                        cx,
                                    );
                                })),
                        )
                        .when_some(reply_target, |row_bar, target| {
                            row_bar.child(
                                ui::Button::new(("nostr-row-reply", ix), "Reply")
                                    .label_size(LabelSize::XSmall)
                                    .tooltip(ui::Tooltip::text(format!(
                                        "Reply via {} ({})",
                                        target.nip_label(),
                                        if target.root_kind == 1 {
                                            "kind:1"
                                        } else {
                                            "kind:1111"
                                        }
                                    )))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.open_reply_compose(target.clone(), window, cx);
                                    })),
                            )
                        })
                        .child(
                            ui::Button::new(("nostr-row-repost", ix), "🔁")
                                .label_size(LabelSize::XSmall)
                                .disabled(inline_busy)
                                .tooltip(ui::Tooltip::text("Repost (NIP-18 kind:6 / kind:16)"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.send_repost(
                                        repost_id.clone(),
                                        repost_author.clone(),
                                        repost_kind,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            ui::Button::new(("nostr-row-zap", ix), zap_text)
                                .label_size(LabelSize::XSmall)
                                .toggle_state(inline_zapping)
                                .tooltip(ui::Tooltip::text(
                                    "Zap via NIP-57 Lightning or NIP-61 Cashu Nutzap",
                                ))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.selected = Some(zap_id.clone());
                                    this.detail_meta_expanded = false;
                                    this.toggle_zap_strip(
                                        zap_id.clone(),
                                        zap_author.clone(),
                                        zap_label.clone(),
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
            })
            .when(selected, |el| {
                el.child(
                    Label::new(display_text(&trailer))
                        .size(LabelSize::XSmall)
                        .color(Color::Hint)
                        .truncate(),
                )
            })
            .on_click(cx.listener({
                let is_article = row.event.kind == 30023;
                let article_content = if is_article {
                    Some(row.event.content.clone())
                } else {
                    None
                };
                move |this, _, _, cx| {
                    if let Some(content) = &article_content {
                        this.ensure_article_markdown(&id, content, cx);
                    }
                    this.selected = Some(id.clone());
                    this.detail_meta_expanded = false;
                    this.detail_scroll_handle
                        .set_offset(gpui::point(px(0.), px(0.)));
                    cx.notify();
                }
            }))
    }

    /// A note's media: an embedded `MediaWidget` for video, a fetched image,
    /// or a blurhash/host placeholder with its labelled fetch click. Every
    /// line truncates (the narrow-pane ruling).
    pub(super) fn media_block(
        &self,
        ix: usize,
        id: &str,
        preview: Option<Arc<RenderImage>>,
        meta: MediaAttachment,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let url = meta.url;
        let host = host_of(&url).to_owned();
        let id = id.to_string();
        if meta.kind == MediaAttachmentKind::Video {
            if let Some(widget) = self.video_widgets.get(&id) {
                // The widget is embedded in this render: arm its visibility
                // heartbeat so the watchdog suspends it once it leaves the
                // screen (F023).
                widget.update(cx, |widget, cx| widget.mark_visible(cx));
                return div()
                    .id(SharedString::from(format!("nostr-video-{ix}")))
                    .debug_selector(move || format!("nostr-video-{ix}"))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .debug_selector(move || format!("nostr-video-box-{ix}"))
                            .w_full()
                            .h(px(FETCHED_IMAGE_HEIGHT as f32))
                            .flex()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded_sm()
                            .child(widget.clone()),
                    )
                    .child(
                        Label::new(format!("video from {host}"))
                            .size(LabelSize::XSmall)
                            .color(Color::Hint)
                            .truncate(),
                    )
                    .into_any_element();
            }
            return div()
                .id(SharedString::from(format!("nostr-media-{ix}")))
                .debug_selector(move || format!("nostr-media-{ix}"))
                .child(
                    div()
                        .id(SharedString::from(format!("nostr-load-video-{ix}")))
                        .debug_selector(move || format!("nostr-load-video-{ix}"))
                        .min_w_0()
                        .overflow_hidden()
                        .rounded_sm()
                        .px_1()
                        .h_6()
                        .flex()
                        .items_center()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .cursor_pointer()
                        .child(
                            Label::new(format!("Load video from {host}"))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.load_video(id.clone(), url.clone(), cx);
                        })),
                )
                .into_any_element();
        }
        let request = self.image_requests.get(&id);
        let loading = request.is_some_and(|request| matches!(request.state, Load::Loading));
        if let Some(fetched) = self.fetched_images.get(&id) {
            return div()
                .id(SharedString::from(format!("nostr-fetched-image-{ix}")))
                .debug_selector(move || format!("nostr-fetched-image-{ix}"))
                .child(
                    img(ImageSource::Render(fetched.clone()))
                        .max_h(px(FETCHED_IMAGE_HEIGHT as f32))
                        .w_full()
                        .object_fit(ObjectFit::ScaleDown)
                        .rounded_sm(),
                )
                .child(
                    Label::new(format!("image fetched from {host}"))
                        .size(LabelSize::XSmall)
                        .color(Color::Hint)
                        .truncate(),
                )
                .into_any_element();
        }
        let has_preview = preview.is_some();
        div()
            .id(SharedString::from(format!("nostr-media-{ix}")))
            .debug_selector(move || format!("nostr-media-{ix}"))
            .when_some(preview, |el, preview| {
                el.child(
                    img(ImageSource::Render(preview))
                        .w_full()
                        .h(px(MEDIA_PREVIEW_HEIGHT as f32))
                        .object_fit(ObjectFit::Cover)
                        .rounded_sm(),
                )
            })
            .when(has_preview, |el| {
                el.child(
                    Label::new("blurhash placeholder — the image is not fetched")
                        .size(LabelSize::XSmall)
                        .color(Color::Hint)
                        .truncate(),
                )
            })
            .when(!loading, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("nostr-load-image-{ix}")))
                        .debug_selector(move || format!("nostr-load-image-{ix}"))
                        .min_w_0()
                        .overflow_hidden()
                        .rounded_sm()
                        .px_1()
                        .h_6()
                        .flex()
                        .items_center()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .cursor_pointer()
                        .child(
                            Label::new(format!("Load the image from {host}"))
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.fetch_image(id.clone(), url.clone(), cx);
                        })),
                )
            })
            .when_some(
                request.and_then(|request| Self::request_line(request, "fetching the image…")),
                |el, line| el.child(line),
            )
            .into_any_element()
    }

    fn rows(
        &self,
        rows: &[Row],
        indent: bool,
        scroll_handle: &ScrollHandle,
        tracker: &ContributionTracker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let names = self.names_of(rows);
        let offset = local_offset();
        let now = OffsetDateTime::now_utc();
        let frame_id = if indent {
            "nostr-thread-scroll-frame"
        } else {
            "nostr-alerts-scroll-frame"
        };
        let scrollbar_id = if indent {
            "nostr-thread-scrollbar"
        } else {
            "nostr-alerts-scrollbar"
        };
        let inner = v_flex()
            .id("nostr-viewer-rows")
            .debug_selector(|| "nostr-viewer-rows".into())
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll_handle)
            .gap_0p5()
            .p_1()
            .pr_3()
            .children(
                rows.iter()
                    .enumerate()
                    .map(|(ix, row)| self.row(ix, row, indent, &names, offset, now, tracker, cx)),
            );
        div()
            .id(frame_id)
            .relative()
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .overflow_hidden()
            .child(inner)
            .custom_scrollbars(
                ui::Scrollbars::always_visible(ui::ScrollAxes::Vertical)
                    .id(scrollbar_id)
                    .tracked_scroll_handle(scroll_handle),
                window,
                cx,
            )
    }

    /// One collapsed record group: the name, the exact count, the group's
    /// time and the expand toggle. The count is exact and nothing is
    /// dropped either way; a re-collapse clears a selection that is no
    /// longer on screen.
    #[allow(clippy::too_many_arguments)]
    fn collapsed_row(
        &self,
        ix: usize,
        author: &str,
        name: Option<&str>,
        minute: i64,
        count: usize,
        newest: u64,
        expanded: bool,
        offset: UtcOffset,
        now: OffsetDateTime,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let key = (author.to_string(), minute);
        let author_text = name
            .map(str::to_string)
            .unwrap_or_else(|| short_hex(author));
        let label = format!(
            "{} · published {count} client records {}",
            author_text,
            if expanded { "▾" } else { "▸" },
        );
        div()
            .id(SharedString::from(format!("nostr-collapsed-{ix}")))
            .debug_selector(move || format!("nostr-collapsed-{ix}"))
            .w_full()
            .min_w_0()
            .pl(px(8.))
            .pr_2()
            .py_1()
            .rounded_sm()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .cursor_pointer()
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(avatar(author))
                    .child(
                        div().min_w_0().flex_shrink(1.).child(
                            Label::new(label)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .child(
                        div().ml_auto().flex_shrink_0().child(
                            Label::new(relative_time_text(newest, now, offset))
                                .size(LabelSize::XSmall)
                                .color(Color::Hint),
                        ),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let was_expanded = this.expanded_records.remove(&key);
                if !was_expanded {
                    this.expanded_records.insert(key.clone());
                } else if let Some(row) = this.selected_row()
                    && kind_class(row.event.kind) == KindClass::Record
                {
                    // A record that is no longer shown is no longer
                    // selected; the detail pane follows the screen.
                    this.selected = None;
                }
                cx.notify();
            }))
    }

    /// A day divider: the local date of the day's newest event.
    fn divider(ix: usize, at: u64, now: OffsetDateTime, offset: UtcOffset) -> impl IntoElement {
        let text = day_text(at, now, offset);
        div()
            .id(SharedString::from(format!("nostr-divider-{ix}")))
            .debug_selector(move || format!("nostr-divider-{ix}"))
            .w_full()
            .min_w_0()
            .px_2()
            .py_1()
            .child(
                Label::new(format!("── {text} ──"))
                    .size(LabelSize::XSmall)
                    .color(Color::Hint)
                    .truncate(),
            )
    }

    pub(super) fn render_timeline(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search_ed = if self.search_open {
            Some(self.ensure_search_editor(window, cx))
        } else {
            None
        };
        let search_open = self.search_open;
        let has_search_feed = self.search_feed.is_some();
        let Some(feed) = self.active_timeline_feed().cloned() else {
            return v_flex()
                .size_full()
                .min_h_0()
                .overflow_hidden()
                .children(Self::request_line(
                    &self.archive_request,
                    "Reading the local archive…",
                ))
                .when(self.timeline_filter == TimelineFilter::Following, |el| {
                    el.children(Self::request_line(
                        &self.following_request,
                        "Fetching posts from followed authors on seed relays…",
                    ))
                })
                .child(Self::empty(
                    "No events loaded",
                    "The local relay's archive has not been read yet.",
                ))
                .into_any_element();
        };
        let filtered_rows: Vec<Row>;
        let visible_rows: &[Row] = if self.timeline_filter == TimelineFilter::Bookmarks {
            filtered_rows = feed
                .rows
                .iter()
                .filter(|r| {
                    self.bookmarks_state.contains(&r.event.id)
                        || self
                            .curation_sets
                            .iter()
                            .any(|set| set.event_ids.iter().any(|id| id == &r.event.id))
                })
                .cloned()
                .collect();
            &filtered_rows
        } else if self.timeline_filter == TimelineFilter::Everything || self.mutes_state.is_empty()
        {
            &feed.rows
        } else {
            filtered_rows = feed
                .rows
                .iter()
                .filter(|r| !self.mutes_state.contains(&r.event.author))
                .cloned()
                .collect();
            &filtered_rows
        };
        let muted_count = if self.timeline_filter == TimelineFilter::Bookmarks {
            0
        } else {
            feed.rows.len().saturating_sub(visible_rows.len())
        };
        let names = self.names_of(&feed.rows);
        let tracker = ContributionTracker::from_rows(&feed.rows);
        let offset = local_offset();
        let lines = timeline_lines(
            visible_rows,
            &names,
            self.timeline_filter,
            self.follows.as_ref(),
            &self.expanded_records,
            offset,
        );
        let heading = if muted_count > 0 {
            format!(
                "{} · {} events ({} muted), newest first",
                feed.name,
                visible_rows.len(),
                muted_count
            )
        } else {
            format!(
                "{} · {} events, newest first",
                feed.name,
                visible_rows.len()
            )
        };
        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .flex_wrap()
                            .child(
                                div().min_w_0().flex_shrink(1.).child(
                                    Label::new(heading)
                                        .size(LabelSize::Small)
                                        .color(Color::Default)
                                        .truncate(),
                                ),
                            )
                            .child(
                                h_flex()
                                    .ml_auto()
                                    .min_w_0()
                                    .flex_wrap()
                                    .justify_end()
                                    .gap_1()
                                    .child(
                                        ui::Button::new(
                                            "nostr-timeline-new-note",
                                            if self.has_composer_draft(cx)
                                                && !self.is_composer_open(cx)
                                            {
                                                "+ Resume Draft"
                                            } else {
                                                "+ New Note"
                                            },
                                        )
                                        .style(ui::ButtonStyle::Filled)
                                        .label_size(LabelSize::XSmall)
                                        .tooltip(ui::Tooltip::text(
                                            "Compose a public Nostr kind:1 note (Ctrl/Cmd+Shift+N)",
                                        ))
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.toggle_compose(window, cx);
                                            }),
                                        ),
                                    )
                                    .child(self.filter_button(
                                        "nostr-filter-reading",
                                        "For reading",
                                        TimelineFilter::ForReading,
                                        cx,
                                    ))
                                    .child(self.filter_button(
                                        "nostr-filter-following",
                                        "Following",
                                        TimelineFilter::Following,
                                        cx,
                                    ))
                                    .child(self.filter_button(
                                        "nostr-filter-threads",
                                        "Threads",
                                        TimelineFilter::Threads,
                                        cx,
                                    ))
                                    .child(self.filter_button(
                                        "nostr-filter-replies",
                                        "Replies",
                                        TimelineFilter::Replies,
                                        cx,
                                    ))
                                    .child(self.filter_button(
                                        "nostr-filter-bookmarks",
                                        "Bookmarks",
                                        TimelineFilter::Bookmarks,
                                        cx,
                                    ))
                                    .child(self.filter_button(
                                        "nostr-filter-everything",
                                        "Everything",
                                        TimelineFilter::Everything,
                                        cx,
                                    ))
                                    .child(
                                        ui::Button::new(
                                            "nostr-timeline-search-toggle",
                                            if search_open { "Search ▾" } else { "Search" },
                                        )
                                        .label_size(LabelSize::XSmall)
                                        .toggle_state(search_open || has_search_feed)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                use gpui::Focusable as _;
                                                this.search_open = !this.search_open;
                                                if this.search_open {
                                                    let ed = this.ensure_search_editor(window, cx);
                                                    ed.update(cx, |ed, cx| {
                                                        window.focus(&ed.focus_handle(cx), cx);
                                                    });
                                                } else {
                                                    this.search_feed = None;
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        ui::Button::new("nostr-timeline-refresh", "Refresh")
                                            .label_size(LabelSize::XSmall)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.search_feed = None;
                                                if this.timeline_filter == TimelineFilter::Following
                                                {
                                                    if !matches!(
                                                        this.follows,
                                                        Some(Follows::Authors(_))
                                                    ) {
                                                        this.load_follows(cx);
                                                    } else {
                                                        this.load_following_feed(cx);
                                                    }
                                                } else {
                                                    this.load_archive(cx);
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .when_some(search_ed, |col, ed| {
                        col.child(
                            h_flex()
                                .w_full()
                                .pt_1()
                                .gap_1()
                                .min_w_0()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(cx.theme().colors().border)
                                        .bg(cx.theme().colors().editor_background)
                                        .child(ed),
                                )
                                .child(
                                    ui::Button::new("nostr-search-local", "Local")
                                        .label_size(LabelSize::XSmall)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_search(SearchMode::Local, cx);
                                        })),
                                )
                                .child(
                                    ui::Button::new("nostr-search-nip50", "NIP-50")
                                        .style(ui::ButtonStyle::Filled)
                                        .label_size(LabelSize::XSmall)
                                        .tooltip(ui::Tooltip::text(
                                            "Search local, seed, and your kind: 10007 NIP-50 search relays",
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_search(SearchMode::Nip50, cx);
                                        })),
                                )
                                .child(
                                    ui::Button::new("nostr-search-nip50-wot", "WoT")
                                        .label_size(LabelSize::XSmall)
                                        .tooltip(ui::Tooltip::text(
                                            "NIP-50 search with observer:<your-pubkey> for WoT-ranked relays (e.g. search.brainstorm.world)",
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_search(SearchMode::Nip50Wot, cx);
                                        })),
                                )
                                .child(
                                    ui::Button::new("nostr-search-scoped-relay", "Relay")
                                        .label_size(LabelSize::XSmall)
                                        .tooltip(ui::Tooltip::text(
                                            "Browse one or more comma-separated wss:// relays exclusively (role: scoped)",
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.run_search(SearchMode::ScopedRelay, cx);
                                        })),
                                )
                                .when(has_search_feed, |row| {
                                    row.child(
                                        ui::Button::new("nostr-search-clear", "Clear")
                                            .label_size(LabelSize::XSmall)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.search_feed = None;
                                                this.selected = None;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .when(!KaskSettings::get_global(cx).nostr.seed_relays.is_empty(), |col| {
                            let seed_relays =
                                KaskSettings::get_global(cx).nostr.seed_relays.clone();
                            col.child(
                                h_flex()
                                    .w_full()
                                    .pt_0p5()
                                    .gap_1()
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        Label::new("Relays:")
                                            .size(LabelSize::XSmall)
                                            .color(Color::Muted),
                                    )
                                    .children(seed_relays.into_iter().enumerate().map(
                                        |(idx, url)| {
                                            let label = host_of(&url);
                                            let target = url.clone();
                                            ui::Button::new(
                                                ("nostr-relay-chip", idx),
                                                label,
                                            )
                                            .label_size(LabelSize::XSmall)
                                            .tooltip(ui::Tooltip::text(format!(
                                                "Browse {url} exclusively (role: scoped)"
                                            )))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.run_scoped_relay_url(target.clone(), cx);
                                            }))
                                        },
                                    )),
                            )
                        })
                    })
                    .children(Self::request_line(&self.search_request, "Searching…"))
                    .child(Self::remarks(&feed.remarks))
                    .children(Self::request_line(
                        &self.archive_request,
                        "Reading the local archive…",
                    ))
                    .when(self.timeline_filter == TimelineFilter::Following, |el| {
                        el.children(Self::request_line(
                            &self.following_request,
                            "Fetching posts from followed authors on seed relays…",
                        ))
                    })
                    .children(Self::failure_line(&self.reactions_request))
                    .children(Self::failure_line(&self.follows_request)),
            )
            .child(if lines.is_empty() {
                let (title, hint) = empty_timeline(
                    self.timeline_filter,
                    self.follows.as_ref(),
                    feed.rows.is_empty(),
                );
                Self::empty(title, hint).into_any_element()
            } else {
                let now = OffsetDateTime::now_utc();
                let line_elements: Vec<AnyElement> = lines
                    .iter()
                    .enumerate()
                    .map(|(ix, line)| match line {
                        TimelineLine::Divider { at } => {
                            Self::divider(ix, *at, now, offset).into_any_element()
                        }
                        TimelineLine::Entry { row } => self
                            .row(ix, row, false, &names, offset, now, &tracker, cx)
                            .into_any_element(),
                        TimelineLine::Collapsed {
                            author,
                            name,
                            minute,
                            count,
                            newest,
                        } => {
                            let expanded =
                                self.expanded_records.contains(&(author.clone(), *minute));
                            self.collapsed_row(
                                ix,
                                author,
                                name.as_deref(),
                                *minute,
                                *count,
                                *newest,
                                expanded,
                                offset,
                                now,
                                cx,
                            )
                            .into_any_element()
                        }
                    })
                    .collect();
                let inner = v_flex()
                    .id("nostr-viewer-rows")
                    .debug_selector(|| "nostr-viewer-rows".into())
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.timeline_scroll_handle)
                    .gap_0p5()
                    .p_1()
                    .pr_3()
                    .children(line_elements);
                div()
                    .id("nostr-timeline-scroll-frame")
                    .relative()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .overflow_hidden()
                    .child(inner)
                    .custom_scrollbars(
                        ui::Scrollbars::always_visible(ui::ScrollAxes::Vertical)
                            .id("nostr-timeline-scrollbar")
                            .tracked_scroll_handle(&self.timeline_scroll_handle),
                        window,
                        cx,
                    )
                    .into_any_element()
            })
            .children(
                self.selected_row()
                    .map(|row| self.detail(row, &names, &tracker, window, cx)),
            )
            .into_any_element()
    }

    pub(super) fn render_notifications(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let request = Self::request_line(
            &self.notifications_request,
            "Loading notifications from relays…",
        );
        let Some(feed) = &self.notifications_feed else {
            return v_flex()
                .size_full()
                .min_h_0()
                .overflow_hidden()
                .children(request)
                .child(Self::empty(
                    "No notifications loaded",
                    "Replies, mentions, reactions, and comments tagging your identity appear here.",
                ))
                .into_any_element();
        };
        let filtered: Vec<Row> = feed
            .rows
            .iter()
            .filter(|r| self.alert_filter.matches(r))
            .cloned()
            .collect();
        let unread = self.unread_alert_count();
        let names = self.names_of(&feed.rows);
        let tracker = ContributionTracker::from_rows(&feed.rows);
        let selected_row = self
            .selected
            .as_ref()
            .and_then(|id| filtered.iter().find(|row| &row.event.id == id));
        let active_filter = self.alert_filter;
        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .border_b_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .flex_wrap()
                            .items_center()
                            .children(
                                [
                                    (AlertFilter::All, "All"),
                                    (AlertFilter::Replies, "Replies"),
                                    (AlertFilter::Mentions, "Mentions"),
                                    (AlertFilter::Reactions, "Reactions"),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(ix, (filter, label))| {
                                    ui::Button::new(("nostr-alert-filter", ix), label)
                                        .label_size(LabelSize::XSmall)
                                        .toggle_state(active_filter == filter)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.alert_filter = filter;
                                            cx.notify();
                                        }))
                                }),
                            )
                            .when(unread > 0, |row| {
                                row.child(
                                    ui::Button::new("nostr-alerts-mark-read", "Mark read")
                                        .label_size(LabelSize::XSmall)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.mark_alerts_read();
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    .child(Self::remarks(&feed.remarks)),
            )
            .children(request)
            .child(
                v_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(if filtered.is_empty() {
                        Self::empty(
                            "No notifications",
                            "No matching replies, mentions, reactions, or comments were returned.",
                        )
                        .into_any_element()
                    } else {
                        self.rows(
                            &filtered,
                            false,
                            &self.notifications_scroll_handle,
                            &tracker,
                            window,
                            cx,
                        )
                        .into_any_element()
                    }),
            )
            .when_some(selected_row, |el, row| {
                el.child(self.detail(row, &names, &tracker, window, cx))
            })
            .into_any_element()
    }

    pub(super) fn render_conversation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let request = Self::request_line(
            &self.thread_request,
            "Asking the local relay and the seed relays…",
        );
        let Some(conversation) = &self.conversation else {
            return v_flex()
                .size_full()
                .children(request)
                .child(Self::empty(
                    "No conversation",
                    "Select a note in the timeline and read its conversation, or ask for one in the chat below.",
                ))
                .into_any_element();
        };
        let missing = conversation.missing.len();
        let names = self.names_of(&conversation.rows);
        let tracker = ContributionTracker::from_rows(&conversation.rows);
        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .px_2()
                    .py_1()
                    .when(!self.conversation_back.is_empty(), |el| {
                        el.child(div().child(
                            ui::Button::new("nostr-conversation-back", "Back")
                                .label_size(LabelSize::XSmall)
                                .tooltip(ui::Tooltip::text(
                                    "Returns to the thread you were reading. Asks the local relay and the seed relays.",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(root) = this.conversation_back.pop() {
                                        this.read_conversation(root, cx);
                                    }
                                })),
                        ))
                    })
                    .child(Self::line(
                        format!(
                            "Conversation {} · {} notes",
                            short_hex(&conversation.root),
                            conversation.rows.len()
                        ),
                        Color::Default,
                    ))
                    .when(missing > 0, |el| {
                        el.child(Self::line(
                            format!(
                                "{missing} referenced notes were not returned by any relay asked: {}",
                                conversation
                                    .missing
                                    .iter()
                                    .map(|id| short_hex(id))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            Color::Warning,
                        ))
                    })
                    .child(Self::remarks(&conversation.remarks))
                    .children(request),
            )
            .child(self.rows(
                &conversation.rows,
                true,
                &self.conversation_scroll_handle,
                &tracker,
                window,
                cx,
            ))
            .children(
                self.selected_row()
                    .map(|row| self.detail(row, &names, &tracker, window, cx)),
            )
            .into_any_element()
    }
}
