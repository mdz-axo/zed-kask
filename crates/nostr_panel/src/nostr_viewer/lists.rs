use super::*;

impl NostrViewer {
    /// Load the operator's newest NIP-51 bookmark (`kind: 10003`) and mute
    /// (`kind: 10000`) lists from the local archive, falling back to seed
    /// relays whenever either list is absent locally so toggling cannot
    /// clobber a remote replaceable list.
    pub(super) fn load_nip51_lists(&mut self, cx: &mut Context<Self>) {
        let Some(mine) = self.my_pubkey_hex(cx) else {
            return;
        };
        let Ok(task) = invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "authors": [mine], "kinds": [10_000, 10_003], "limit": 10 }),
        ) else {
            self.load_nip51_lists_from_relays(mine, true, true, cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            let local_result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                    Some(Err(err)) => Err(err),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            let (newest_mute, newest_bookmarks) = match local_result {
                Ok(feed) => Self::extract_nip51_from_rows(&feed.rows),
                Err(_) => (None, None),
            };
            this.update(cx, |this, cx| {
                let need_mute = newest_mute.is_none();
                let need_bookmarks = newest_bookmarks.is_none();
                if let Some((_, muted, m_tags, m_content)) = newest_mute {
                    this.mutes_state = ReplaceableListState::Confirmed(muted);
                    this.mutes_preserved = (m_tags, m_content);
                } else {
                    this.mutes_state = ReplaceableListState::LoadingRelays;
                }
                if let Some((_, bookmarked, b_tags, b_content)) = newest_bookmarks {
                    this.bookmarks_state = ReplaceableListState::Confirmed(bookmarked);
                    this.bookmarks_preserved = (b_tags, b_content);
                } else {
                    this.bookmarks_state = ReplaceableListState::LoadingRelays;
                }
                if need_mute || need_bookmarks {
                    this.load_nip51_lists_from_relays(mine, need_mute, need_bookmarks, cx);
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    #[allow(clippy::type_complexity)]
    fn extract_nip51_from_rows(
        rows: &[Row],
    ) -> (
        Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)>,
        Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)>,
    ) {
        let mut newest_mute: Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)> =
            None;
        let mut newest_bookmarks: Option<(
            u64,
            BTreeSet<String>,
            Vec<Vec<String>>,
            Option<String>,
        )> = None;
        for row in rows {
            let preserved_tags = |tags: &[Vec<String>]| -> Vec<Vec<String>> {
                tags.iter()
                    .filter(|t| {
                        t.first()
                            .map(String::as_str)
                            .is_some_and(|n| !n.is_empty() && n != "e" && n != "p")
                    })
                    .cloned()
                    .collect()
            };
            let preserved_content =
                (!row.event.content.is_empty()).then(|| row.event.content.clone());
            match row.event.kind {
                10_000 => {
                    if newest_mute
                        .as_ref()
                        .is_none_or(|(at, _, _, _)| row.event.created_at >= *at)
                    {
                        newest_mute = Some((
                            row.event.created_at,
                            follows_of(&row.event),
                            preserved_tags(&row.event.tags),
                            preserved_content,
                        ));
                    }
                }
                10_003 => {
                    if newest_bookmarks
                        .as_ref()
                        .is_none_or(|(at, _, _, _)| row.event.created_at >= *at)
                    {
                        let ids = row
                            .event
                            .tags
                            .iter()
                            .filter_map(|tag| {
                                (tag.first().map(String::as_str) == Some("e"))
                                    .then(|| tag.get(1).filter(|v| !v.is_empty()).cloned())
                                    .flatten()
                            })
                            .collect();
                        newest_bookmarks = Some((
                            row.event.created_at,
                            ids,
                            preserved_tags(&row.event.tags),
                            preserved_content,
                        ));
                    }
                }
                _ => {}
            }
        }
        (newest_mute, newest_bookmarks)
    }

    /// Apply a relay list read to the NIP-51 states. An incomplete fan-out
    /// (`every_relay_finished: false`) is not evidence of absence or of the
    /// complete set: leave both states non-mutable so a toggle cannot
    /// publish a replacement from a partial read (F024).
    pub(super) fn apply_nip51_relay_feed(
        &mut self,
        feed: &Feed,
        need_mute: bool,
        need_bookmarks: bool,
    ) {
        if !feed.complete {
            let error = "relay read incomplete: not every relay finished; refusing to treat the list as complete.";
            if need_mute {
                self.mutes_state = ReplaceableListState::RelayError(error.to_string());
            }
            if need_bookmarks {
                self.bookmarks_state = ReplaceableListState::RelayError(error.to_string());
            }
            return;
        }
        let (newest_mute, newest_bookmarks) = Self::extract_nip51_from_rows(&feed.rows);
        if need_mute {
            self.mutes_state = match newest_mute {
                Some((_, set, m_tags, m_content)) => {
                    self.mutes_preserved = (m_tags, m_content);
                    ReplaceableListState::Confirmed(set)
                }
                None => ReplaceableListState::ConfirmedEmpty,
            };
        }
        if need_bookmarks {
            self.bookmarks_state = match newest_bookmarks {
                Some((_, set, b_tags, b_content)) => {
                    self.bookmarks_preserved = (b_tags, b_content);
                    ReplaceableListState::Confirmed(set)
                }
                None => ReplaceableListState::ConfirmedEmpty,
            };
        }
    }

    fn load_nip51_lists_from_relays(
        &mut self,
        mine: String,
        need_mute: bool,
        need_bookmarks: bool,
        cx: &mut Context<Self>,
    ) {
        let mut kinds = Vec::new();
        if need_mute {
            kinds.push(10_000_u16);
            self.mutes_state = ReplaceableListState::LoadingRelays;
        }
        if need_bookmarks {
            kinds.push(10_003_u16);
            self.bookmarks_state = ReplaceableListState::LoadingRelays;
        }
        if kinds.is_empty() {
            return;
        }
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({ "authors": [mine], "kinds": kinds, "limit": 10 }),
        ) {
            Ok(task) => task,
            Err(err) => {
                if need_mute {
                    self.mutes_state = ReplaceableListState::RelayError(err.clone());
                }
                if need_bookmarks {
                    self.bookmarks_state = ReplaceableListState::RelayError(err);
                }
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(err)) => Err(err),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| {
                match result {
                    Ok(feed) => {
                        this.apply_nip51_relay_feed(&feed, need_mute, need_bookmarks);
                    }
                    Err(err) => {
                        if need_mute {
                            this.mutes_state = ReplaceableListState::RelayError(err.clone());
                        }
                        if need_bookmarks {
                            this.bookmarks_state = ReplaceableListState::RelayError(err);
                        }
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    pub(super) fn toggle_bookmark(&mut self, event_id: String, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let mut next = match self
            .bookmarks_state
            .clone_for_mutation("bookmarks (kind:10003)")
        {
            Ok(set) => set,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        let adding = if next.contains(&event_id) {
            next.remove(&event_id);
            false
        } else {
            next.insert(event_id.clone());
            true
        };
        let ids: Vec<String> = next.iter().cloned().collect();
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();
        let mut args = json!({ "kind": 10_003, "event_ids": ids });
        if !self.bookmarks_preserved.0.is_empty() {
            args["preserved_tags"] = json!(self.bookmarks_preserved.0);
        }
        if let Some(content) = &self.bookmarks_preserved.1 {
            args["preserved_content"] = json!(content);
        }
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_LIST_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            this.bookmarks_state = ReplaceableListState::Confirmed(next);
                            this.reaction_feedback = Some((
                                event_id,
                                true,
                                if adding {
                                    "Bookmarked (NIP-51 kind:10003)".to_string()
                                } else {
                                    "Removed bookmark (NIP-51 kind:10003)".to_string()
                                },
                            ));
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Bookmark update failed: no relay accepted.".to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    pub(super) fn toggle_mute(
        &mut self,
        event_id: String,
        author_hex: String,
        cx: &mut Context<Self>,
    ) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let mut next = match self
            .mutes_state
            .clone_for_mutation("mute list (kind:10000)")
        {
            Ok(set) => set,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        let muting = if next.contains(&author_hex) {
            next.remove(&author_hex);
            false
        } else {
            next.insert(author_hex.clone());
            true
        };
        let pubkeys: Vec<String> = next.iter().cloned().collect();
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();
        let mut args = json!({ "kind": 10_000, "pubkeys": pubkeys });
        if !self.mutes_preserved.0.is_empty() {
            args["preserved_tags"] = json!(self.mutes_preserved.0);
        }
        if let Some(content) = &self.mutes_preserved.1 {
            args["preserved_content"] = json!(content);
        }
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_LIST_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            this.mutes_state = ReplaceableListState::Confirmed(next);
                            this.reaction_feedback = Some((
                                event_id,
                                true,
                                if muting {
                                    "Muted author (NIP-51 kind:10000)".to_string()
                                } else {
                                    "Unmuted author (NIP-51 kind:10000)".to_string()
                                },
                            ));
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Mute list update failed: no relay accepted.".to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }
}
