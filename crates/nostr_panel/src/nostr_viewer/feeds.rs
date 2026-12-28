use super::*;

impl NostrViewer {
    // ── The archive feed ────────────────────────────────────────────

    /// Load notifications tagging the configured identity (`nostr_notifications`).
    pub(super) fn load_notifications(&mut self, cx: &mut Context<Self>) {
        let epoch = self.notifications_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            NOTIFICATIONS_TOOL,
            json!({ "limit": 50 }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_notifications(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(NOTIFICATIONS_TOOL, task.await).and_then(
                    |content| match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{NOTIFICATIONS_TOOL} returned no notifications")),
                    },
                );
            this.update(cx, |this, cx| this.apply_notifications(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_notifications(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.notifications_request.finish(epoch, error) {
            return;
        }
        if let Some(feed) = feed {
            self.load_reactions(&feed, cx);
            self.notifications_feed = Some(feed);
        }
        cx.notify();
    }

    /// Read the local relay's archive. Local: the tool contacts no relay.
    pub fn load_archive(&mut self, cx: &mut Context<Self>) {
        let epoch = self.archive_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "limit": ARCHIVE_PAGE }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_archive(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                    Some(Err(error)) => Err(error),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            this.update(cx, |this, cx| this.apply_archive(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_archive(&mut self, epoch: u64, result: Result<Feed, String>, cx: &mut Context<Self>) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.archive_request.finish(epoch, error) {
            return;
        }
        // A failed load keeps the last feed on screen, under the error.
        if let Some(feed) = feed {
            self.load_reactions(&feed, cx);
            self.load_follows(cx);
            self.show_feed(feed, cx);
        }
        cx.notify();
    }

    pub(super) fn show_feed(&mut self, feed: Feed, cx: &mut Context<Self>) {
        self.feed = Some(feed);
        self.rebuild_media_state(cx);
    }

    /// Rebuild the media state owned by the current archive/Following union.
    /// A refresh must not retain media from rows that are no longer present
    /// in either source, and it must not drop media the other source still
    /// shows. Dropping a `video_widgets` entity releases its player.
    pub(super) fn rebuild_media_state(&mut self, cx: &mut Context<Self>) {
        let mut rows: Vec<Row> = Vec::new();
        if let Some(feed) = &self.feed {
            rows.extend(feed.rows.iter().cloned());
        }
        if let Some(feed) = &self.following_feed {
            rows.extend(feed.rows.iter().cloned());
        }
        let ids: std::collections::BTreeSet<String> =
            rows.iter().map(|row| row.event.id.clone()).collect();
        let (attachments, previews) = media_index_of(&rows);
        self.media_attachments = attachments;
        self.media_previews = previews;
        let retain_by_base_id = |id: &String| {
            let base_id = id.split_once('#').map_or(id.as_str(), |(base, _)| base);
            ids.contains(base_id)
        };
        self.video_widgets.retain(|id, _| retain_by_base_id(id));
        self.article_markdowns.retain(|id, _| ids.contains(id));
        self.fetched_images.retain(|id, _| retain_by_base_id(id));
        self.image_requests.retain(|id, _| retain_by_base_id(id));
        if self.tab == ViewerTab::Timeline
            && self
                .selected
                .as_ref()
                .is_some_and(|selected| !ids.contains(selected))
        {
            self.selected = None;
        }
        self.auto_fetch_followed_media(cx);
    }

    /// Refresh whichever view is currently active (Conversation, Following, or
    /// Archive) after a publish, reaction, or zap.
    pub(super) fn refresh_active_view(&mut self, cx: &mut Context<Self>) {
        self.load_archive(cx);
        match self.tab {
            ViewerTab::Conversation => {
                if let Some(root) = self.conversation.as_ref().map(|c| c.root.clone()) {
                    if !root.is_empty() {
                        self.read_conversation(root, cx);
                    }
                }
            }
            ViewerTab::Timeline if self.timeline_filter == TimelineFilter::Following => {
                if matches!(self.follows, Some(Follows::Authors(_))) {
                    self.load_following_feed(cx);
                }
            }
            _ => {}
        }
    }

    /// Re-load reactions and zap totals for whichever feed/conversation is visible.
    pub(super) fn refresh_reactions_for_active_view(&mut self, cx: &mut Context<Self>) {
        match self.tab {
            ViewerTab::Conversation => {
                if let Some(rows) = self.conversation.as_ref().map(|c| c.rows.clone()) {
                    self.load_reactions_for_rows(&rows, true, cx);
                }
            }
            ViewerTab::Timeline if self.timeline_filter == TimelineFilter::Following => {
                if let Some(rows) = self.following_feed.as_ref().map(|f| f.rows.clone()) {
                    self.load_reactions_for_rows(&rows, true, cx);
                }
            }
            _ => {
                if let Some(rows) = self.feed.as_ref().map(|f| f.rows.clone()) {
                    self.load_reactions_for_rows(&rows, false, cx);
                }
            }
        }
    }

    pub(super) fn my_pubkey_hex(&self, cx: &Context<Self>) -> Option<String> {
        crate::configured_pubkey_hex(cx)
    }

    /// Read the reactions (`kind: 7`) and zap receipts (`kind: 9735`) for a
    /// Fetch NIP-25 `kind: 7` reactions and NIP-57 `kind: 9735` zap receipts
    /// referencing the displayed notes. Always queries the local archive; when
    /// `include_seed_relays` is true (Following / Conversation), also queries
    /// seed relays by `#e` event references (up to 50) so both third-party
    /// reactions and LNURL-server-signed zap receipts are returned and merged.
    fn load_reactions(&mut self, feed: &Feed, cx: &mut Context<Self>) {
        let include_seed = feed.origin != FeedOrigin::Archive;
        self.load_reactions_for_rows(&feed.rows, include_seed, cx);
    }

    pub(super) fn load_reactions_for_rows(
        &mut self,
        rows: &[Row],
        include_seed_relays: bool,
        cx: &mut Context<Self>,
    ) {
        self.reactions.clear();
        self.own_reactions.clear();
        self.zap_totals.clear();
        self.reactions_clipped = false;
        let notes: Vec<String> = rows
            .iter()
            .filter(|row| kind_class(row.event.kind) == KindClass::Note)
            .map(|row| row.event.id.clone())
            .collect();
        if notes.is_empty() {
            cx.notify();
            return;
        }
        let epoch = self.reactions_request.begin();
        cx.notify();
        let local_task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "kinds": [7, 9735], "references": notes, "limit": ARCHIVE_PAGE }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_reactions(epoch, Err(error), cx),
        };

        let seed_task = if include_seed_relays {
            let ref_ids: Vec<String> = notes.iter().take(50).cloned().collect();
            invoke(
                NOSTR_CLIENT_SERVER,
                FETCH_TOOL,
                json!({ "references": ref_ids, "kinds": [7, 9735], "limit": ARCHIVE_PAGE }),
            )
            .ok()
        } else {
            None
        };

        cx.spawn(async move |this, cx| {
            let local_result =
                content_of(ARCHIVE_TOOL, local_task.await).and_then(
                    |content| match parse_surfaced(&content, FeedOrigin::Archive) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                    },
                );
            let merged = match local_result {
                Ok(mut feed) => {
                    if let Some(seed_task) = seed_task {
                        if let Ok(content) = content_of(FETCH_TOOL, seed_task.await) {
                            if let Some(Ok(Surfaced::Feed(seed_feed))) =
                                parse_surfaced(&content, FeedOrigin::Conversation)
                            {
                                let mut seen: HashSet<String> =
                                    feed.rows.iter().map(|r| r.event.id.clone()).collect();
                                for row in seed_feed.rows {
                                    if seen.insert(row.event.id.clone()) {
                                        feed.rows.push(row);
                                    }
                                }
                            }
                        }
                    }
                    Ok(feed)
                }
                Err(err) => Err(err),
            };
            this.update(cx, |this, cx| this.apply_reactions(epoch, merged, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_reactions(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.reactions_request.finish(epoch, error) {
            return;
        }
        if let Some(feed) = feed {
            let (counts, clipped) = reaction_counts(&feed.rows);
            let mine = self.my_pubkey_hex(cx);
            self.reactions = counts;
            self.own_reactions = own_reactions_from(&feed.rows, mine.as_deref());
            self.zap_totals = zap_receipt_totals(&feed.rows);
            self.reactions_clipped = clipped;
        }
        cx.notify();
    }

    /// Read the authors your own newest kind 3 names. The identity is the
    /// `kask.nostr.npub` setting — public data, read from the live
    /// settings, no dispatch; the follows list is one local archive read.
    /// No relay is contacted. A setting that is not a shape the archive
    /// accepts is refused here and never sent, so no error can repeat it.
    pub(super) fn load_follows(&mut self, cx: &mut Context<Self>) {
        let identity = KaskSettings::get_global(cx).nostr.npub.trim().to_string();
        if identity.is_empty() {
            self.follows = Some(Follows::NoIdentity);
            cx.notify();
            return;
        }
        if !identity_is_sendable(&identity) {
            self.follows = Some(Follows::InvalidIdentity);
            cx.notify();
            return;
        }
        let epoch = self.follows_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "kinds": [3], "authors": [identity], "limit": 1 }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_follows(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(match feed.rows.first() {
                        Some(row) => Follows::Authors(follows_of(&row.event)),
                        None => Follows::NoList,
                    }),
                    Some(Err(error)) => Err(error),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            this.update(cx, |this, cx| this.apply_follows(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_follows(
        &mut self,
        epoch: u64,
        result: Result<Follows, String>,
        cx: &mut Context<Self>,
    ) {
        let (follows, error) = match result {
            Ok(follows) => (Some(follows), None),
            Err(error) => (None, Some(error)),
        };
        if !self.follows_request.finish(epoch, error.clone()) {
            return;
        }
        if let Some(follows) = follows {
            match &follows {
                Follows::Authors(set) => {
                    self.follows_state = ReplaceableListState::Confirmed(set.clone());
                }
                Follows::NoList => {
                    // Do not treat local archive absence as confirmed empty;
                    // wait for seed-relay fallback before permitting mutation.
                    self.follows_state = ReplaceableListState::LoadingRelays;
                    self.load_follows_from_relays(cx);
                }
                Follows::NoIdentity | Follows::InvalidIdentity => {
                    self.follows_state = ReplaceableListState::Unloaded;
                }
            }
            self.follows = Some(follows);
            if self.timeline_filter == TimelineFilter::Following
                && matches!(self.follows, Some(Follows::Authors(_)))
            {
                self.load_following_feed(cx);
            }
            self.auto_fetch_followed_media(cx);
        } else if let Some(err) = error {
            self.follows_state = ReplaceableListState::RelayError(err);
        }
        cx.notify();
    }

    /// Read the kind-3 fallback's follow set, refusing a relay fan-out that
    /// did not finish: a partial read must not become the confirmed set a
    /// follow toggle publishes from (F024).
    pub(super) fn follows_from_relay_feed(feed: &Feed) -> Result<Follows, String> {
        if !feed.complete {
            return Err("kind-3 relay read incomplete: not every relay finished.".to_string());
        }
        Ok(match feed.rows.first() {
            Some(row) => Follows::Authors(follows_of(&row.event)),
            None => Follows::NoList,
        })
    }

    /// Fallback when the local archive has no kind 3 for the configured identity:
    /// fetch their kind 3 from the seed relays so Following works without a
    /// prior manual sync.
    fn load_follows_from_relays(&mut self, cx: &mut Context<Self>) {
        let identity = KaskSettings::get_global(cx).nostr.npub.trim().to_string();
        if identity.is_empty() || !identity_is_sendable(&identity) {
            return;
        }
        let epoch = self.follows_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({ "kinds": [3], "authors": [identity], "limit": 1 }),
        ) {
            Ok(task) => task,
            Err(error) => {
                self.follows_state = ReplaceableListState::RelayError(error.clone());
                self.follows_request.finish(epoch, Some(error));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Self::follows_from_relay_feed(&feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| {
                let (follows, error) = match result {
                    Ok(follows) => (Some(follows), None),
                    Err(error) => (None, Some(error)),
                };
                if !this.follows_request.finish(epoch, error.clone()) {
                    return;
                }
                if let Some(follows) = follows {
                    this.follows_state = match &follows {
                        Follows::Authors(set) => ReplaceableListState::Confirmed(set.clone()),
                        Follows::NoList => ReplaceableListState::ConfirmedEmpty,
                        Follows::NoIdentity | Follows::InvalidIdentity => {
                            ReplaceableListState::Unloaded
                        }
                    };
                    this.follows = Some(follows);
                    if this.timeline_filter == TimelineFilter::Following
                        && matches!(this.follows, Some(Follows::Authors(_)))
                    {
                        this.load_following_feed(cx);
                    }
                    this.auto_fetch_followed_media(cx);
                } else if let Some(err) = error {
                    this.follows_state = ReplaceableListState::RelayError(err);
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    /// Fetch recent notes, articles (kind 30023), and profiles (kind 0) for the
    /// authors in `Follows::Authors`. The relay's separate Following cache is
    /// the persistent look-back and the normal display source; the client read
    /// refreshes it with complete signed events. A relay or network failure
    /// degrades to whichever side succeeded.
    pub fn load_following_feed(&mut self, cx: &mut Context<Self>) {
        let Some(Follows::Authors(authors)) = &self.follows else {
            return;
        };
        if authors.is_empty() {
            return;
        }
        let authors_vec: Vec<String> = authors.iter().take(50).cloned().collect();
        let cache_days = following_cache_days(cx);
        let since = following_since(cache_days);
        let epoch = self.following_request.begin();
        cx.notify();

        let mut fetch_request = json!({
            "authors": authors_vec,
            "kinds": [0, 1, 30023],
            "limit": 50,
            "use_outbox": true,
            "include_raw_events": true,
        });
        if let Some(since) = since {
            fetch_request["since"] = json!(since);
        }
        let fetch_task = invoke(NOSTR_CLIENT_SERVER, FETCH_TOOL, fetch_request).ok();

        let mut cache_request = json!({
            "authors": authors_vec,
            "kinds": [0, 1, 30023],
            "limit": FOLLOWING_CACHE_LIMIT,
        });
        if let Some(since) = since {
            cache_request["since"] = json!(since);
        }
        let cache_task = invoke(NOSTR_RELAY_SERVER, CACHE_QUERY_TOOL, cache_request.clone()).ok();

        if fetch_task.is_none() && cache_task.is_none() {
            return self.apply_following_feed(
                epoch,
                Err("no tool invoker is wired".to_string()),
                cx,
            );
        }
        cx.spawn(async move |this, cx| {
            let cached = match cache_task {
                Some(task) => Some(
                    content_of(CACHE_QUERY_TOOL, task.await)
                        .and_then(|content| parse_following_feed(CACHE_QUERY_TOOL, &content)),
                ),
                None => None,
            };
            let fresh = match fetch_task {
                Some(task) => Some(content_of(FETCH_TOOL, task.await)),
                None => None,
            };
            let result = assemble_following_feed(cached, fresh, cache_request).await;
            this.update(cx, |this, cx| this.apply_following_feed(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_following_feed(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.following_request.finish(epoch, error) {
            return;
        }
        if let Some(mut feed) = feed {
            // NIP-23: an addressable article is one logical document;
            // show only its latest version in the reader feed.
            feed.rows = crate::reader::latest_article_rows(feed.rows);
            self.load_reactions(&feed, cx);
            self.following_feed = Some(feed);
            // The refresh replaces the Following source; media from rows it
            // no longer contains is dropped unless the archive still shows it.
            self.rebuild_media_state(cx);
        }
        cx.notify();
    }

    pub(super) fn is_followed_author(&self, author: &str) -> bool {
        matches!(&self.follows, Some(Follows::Authors(authors)) if authors.contains(author))
    }

    pub(super) fn load_video(&mut self, id: String, url: String, cx: &mut Context<Self>) {
        if self.video_widgets.contains_key(&id) {
            return;
        }
        let stream_max_height = if cx.try_global::<settings::SettingsStore>().is_some() {
            kask_bridge::KaskSettings::get_global(cx)
                .media
                .stream_max_height
        } else {
            hkask_media_widget::DEFAULT_STREAM_MAX_HEIGHT
        };
        let widget = cx.new(|cx| {
            let mut widget =
                MediaWidget::new(MediaRef::new(SharedString::from(url), MediaKind::Video), cx);
            widget.set_stream_max_height(stream_max_height, cx);
            widget.load(cx);
            widget
        });
        // The row may have left the archive/Following union while the player
        // was loading; do not resurrect it. Secondary media attachments key
        // video widgets as `"{event_id}#media-{ix}"`, while `media_attachments`
        // is keyed by the base `event_id` (GI-238).
        let base_id = id.split_once('#').map_or(id.as_str(), |(base, _)| base);
        if !self.media_attachments.contains_key(base_id) {
            return;
        }
        self.video_widgets.insert(id, widget);
        cx.notify();
    }

    pub(super) fn ensure_article_markdown(
        &mut self,
        id: &str,
        content: &str,
        cx: &mut Context<Self>,
    ) {
        if self.article_markdowns.contains_key(id) {
            return;
        }
        let text = content.to_string();
        let md = cx.new(|cx| Markdown::new(text.into(), None, None, cx));
        self.article_markdowns.insert(id.to_string(), md);
    }

    pub(super) fn fetch_platform_video(&mut self, url: String, cx: &mut Context<Self>) {
        let epoch = self
            .link_video_requests
            .entry(url.clone())
            .or_insert_with(Request::new)
            .begin();
        cx.notify();
        let task = match invoke(MEDIA_SERVER, MEDIA_VIDEO_FETCH_TOOL, json!({ "url": url })) {
            Ok(task) => task,
            Err(error) => return self.apply_fetched_platform_video(url, epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = async {
                let content = content_of(MEDIA_VIDEO_FETCH_TOOL, task.await)?;
                let path = content
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("{MEDIA_VIDEO_FETCH_TOOL} returned no path"))?
                    .to_string();
                approve_gallery_media_path(std::path::Path::new(&path))
                    .map_err(|error| format!("approve fetched video {path}: {error}"))?;
                Ok(path)
            }
            .await;
            this.update(cx, |this, cx| {
                this.apply_fetched_platform_video(url, epoch, result, cx)
            })
            .log_err();
        })
        .detach();
    }

    fn apply_fetched_platform_video(
        &mut self,
        url: String,
        epoch: u64,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let (path, error) = match result {
            Ok(path) => (Some(path), None),
            Err(error) => (None, Some(error)),
        };
        let Some(request) = self.link_video_requests.get_mut(&url) else {
            return;
        };
        if !request.finish(epoch, error) {
            return;
        }
        if let Some(path) = path {
            let stream_max_height = if cx.try_global::<settings::SettingsStore>().is_some() {
                kask_bridge::KaskSettings::get_global(cx)
                    .media
                    .stream_max_height
            } else {
                hkask_media_widget::DEFAULT_STREAM_MAX_HEIGHT
            };
            let widget = cx.new(|cx| {
                let mut widget = MediaWidget::new(
                    MediaRef::new(SharedString::from(path), MediaKind::Video),
                    cx,
                );
                widget.set_stream_max_height(stream_max_height, cx);
                widget.load(cx);
                widget
            });
            self.link_video_widgets.insert(url, widget);
        }
        cx.notify();
    }

    fn auto_fetch_followed_media(&mut self, cx: &mut Context<Self>) {
        let mut to_fetch_images = Vec::new();
        let mut to_load_videos = Vec::new();
        for feed in [self.feed.as_ref(), self.following_feed.as_ref()]
            .into_iter()
            .flatten()
        {
            for row in &feed.rows {
                if !self.is_followed_author(&row.event.author) {
                    continue;
                }
                let Some(meta) = self.media_attachments.get(&row.event.id).cloned() else {
                    continue;
                };
                match meta.kind {
                    MediaAttachmentKind::Image => {
                        if !self.fetched_images.contains_key(&row.event.id)
                            && !self.image_requests.contains_key(&row.event.id)
                        {
                            to_fetch_images.push((row.event.id.clone(), meta.url));
                        }
                    }
                    MediaAttachmentKind::Video => {
                        if !self.video_widgets.contains_key(&row.event.id) {
                            to_load_videos.push((row.event.id.clone(), meta.url));
                        }
                    }
                }
            }
        }
        for (id, url) in to_fetch_images {
            self.fetch_image(id, url, cx);
        }
        for (id, url) in to_load_videos {
            self.load_video(id, url, cx);
        }
    }
}

/// The effective `kask.nostr.relay.cache_days`, or the shared default when
/// the settings global is not available (tests, early startup).
fn following_cache_days(cx: &Context<NostrViewer>) -> u32 {
    if cx.try_global::<settings::SettingsStore>().is_some() {
        kask_bridge::KaskSettings::get_global(cx)
            .nostr
            .relay
            .cache_days
    } else {
        hkask_ipc_wire::nostr_wire::DEFAULT_RELAY_CACHE_DAYS
    }
}

/// The look-back window as an inclusive lower bound. `0` means no age bound,
/// matching the cache's disabled-eviction setting.
pub(super) fn following_since(cache_days: u32) -> Option<u64> {
    if cache_days == 0 {
        return None;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Some(now.saturating_sub(u64::from(cache_days) * 86_400))
}

fn parse_following_feed(tool: &str, content: &serde_json::Value) -> Result<Feed, String> {
    match parse_surfaced(content, FeedOrigin::Conversation) {
        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
        Some(Err(error)) => Err(error),
        _ => Err(format!("{tool} returned no list of events")),
    }
}

/// Merge the persistent cache with the fresh read: a fresh row replaces a
/// cached duplicate, then the combined set is ordered newest-first. The
/// timeline renderer preserves input order, so the sort must happen here.
pub(super) fn merge_following_rows(
    cache_rows: Vec<Row>,
    fresh_rows: Vec<Row>,
    limit: usize,
) -> Vec<Row> {
    let mut by_id = std::collections::BTreeMap::new();
    for row in cache_rows {
        by_id.insert(row.event.id.clone(), row);
    }
    for row in fresh_rows {
        by_id.insert(row.event.id.clone(), row);
    }
    let mut rows: Vec<Row> = by_id.into_values().collect();
    rows.sort_by(|a, b| {
        b.event
            .created_at
            .cmp(&a.event.created_at)
            .then_with(|| b.event.id.cmp(&a.event.id))
    });
    rows.truncate(limit);
    rows
}

/// Decide what the Following feed shows from the two independent reads. The
/// cache is the persistent look-back and the normal display source; the
/// fresh read updates it and wins duplicate rows. Either side can fail
/// without losing the other.
async fn assemble_following_feed(
    cached: Option<Result<Feed, String>>,
    fresh_content: Option<Result<serde_json::Value, String>>,
    cache_request: serde_json::Value,
) -> Result<Feed, String> {
    let mut cache_error = None;
    let mut cache_feed = match cached {
        Some(Ok(feed)) => Some(feed),
        Some(Err(error)) => {
            cache_error = Some(error);
            None
        }
        None => None,
    };

    let mut fresh_error = None;
    let mut fresh_feed = None;
    let mut raw_events = Vec::new();
    match fresh_content {
        Some(Ok(content)) => {
            raw_events = content
                .get("raw_events")
                .and_then(|value| value.as_array())
                .cloned()
                .unwrap_or_default();
            match parse_following_feed(FETCH_TOOL, &content) {
                Ok(feed) => fresh_feed = Some(feed),
                Err(error) => fresh_error = Some(error),
            }
        }
        Some(Err(error)) => fresh_error = Some(error),
        None => {}
    }

    // Only a reachable cache can be updated. Ingest the complete signed
    // events, then re-read so the persistent window is the display source.
    if cache_feed.is_some() && !raw_events.is_empty() {
        match invoke(
            NOSTR_RELAY_SERVER,
            CACHE_INGEST_TOOL,
            json!({ "events": raw_events }),
        ) {
            Ok(task) => match content_of(CACHE_INGEST_TOOL, task.await) {
                Ok(report) => {
                    let invalid = report
                        .get("invalid")
                        .and_then(|value| value.as_u64())
                        .unwrap_or(0);
                    if invalid > 0 {
                        log::warn!(
                            "nostr panel: the Following cache refused {invalid} unverified events"
                        );
                    }
                }
                Err(error) => {
                    log::warn!("nostr panel: the Following cache ingest failed: {error}");
                }
            },
            Err(error) => {
                log::warn!("nostr panel: the Following cache ingest could not start: {error}");
            }
        }
        if let Ok(task) = invoke(NOSTR_RELAY_SERVER, CACHE_QUERY_TOOL, cache_request) {
            if let Ok(content) = content_of(CACHE_QUERY_TOOL, task.await)
                && let Ok(feed) = parse_following_feed(CACHE_QUERY_TOOL, &content)
            {
                cache_feed = Some(feed);
            }
        }
    }

    match (fresh_feed, cache_feed) {
        (Some(mut fresh), Some(cache)) => {
            fresh.rows = merge_following_rows(cache.rows, fresh.rows, FOLLOWING_CACHE_LIMIT);
            Ok(fresh)
        }
        (Some(fresh), None) => Ok(fresh),
        (None, Some(mut cache)) => {
            cache.name = SharedString::from("Following cache");
            cache.remarks.push(Remark {
                text: SharedString::from("Live refresh failed; showing the cached Following feed."),
                caveat: true,
            });
            Ok(cache)
        }
        (None, None) => Err(fresh_error
            .or(cache_error)
            .unwrap_or_else(|| "the Following feed is unavailable".to_string())),
    }
}
