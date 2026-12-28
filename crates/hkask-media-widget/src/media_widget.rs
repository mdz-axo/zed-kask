//! The `MediaWidget` GPUI view — dispatches on `MediaKind` and renders the
//! appropriate media (image via `img()`, SVG via `img()`, audio via `rodio`
//! with transport controls, video via FFmpeg → `RenderImage` → `img()`).
//!
//! When the parsed block carries an OMC concept tag + provenance (the
//! `media_block::enrich_with_omc_and_provenance` path), the widget also renders
//! the **Explain** affordance: dispatches the OMC-aware explain tool
//! (`describe_image` or `gallery_analyze`) via `shared_tool_invoker()`. The OMC
//! concept drives the tool selection — ontology-bounded affordances.

use futures::AsyncReadExt as _;
use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, ImageSource, InteractiveElement,
    IntoElement, ObjectFit, ParentElement, RenderImage, SharedString, Styled, StyledImage,
    Subscription, Task, Window, div, img,
};
use gpui_util::ResultExt as _;
use hkask_bridge_ontology::omc::explain_tool_for;
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::BlockProvenance;
use http_client::{AsyncBody, HttpClient, HttpRequestExt as _, RedirectPolicy, Request};
use smallvec::SmallVec;
use theme::ActiveTheme;
use ui::prelude::*;

use crate::audio_player::{AudioPlayer, AudioPoll};
use crate::media_ref::{
    MediaBlockBody, MediaKind, MediaRef, MediaStorage, PathMediaStorage, ResolvedMedia,
    approve_gallery_media_path, is_gallery_reauthorization_error,
};
use crate::transport::{TransportBar, TransportEvent, TransportState, next_speed};
use crate::video_decoder::{
    DISPLAY_POLL_INTERVAL, DecodedFrame, PlaybackBudget, VideoPlaybackEvent, WidgetVideoPlayer,
};
#[cfg(feature = "bench-support")]
use crate::video_decoder::{PlaybackState, VideoDeliveryStats};

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A playing/loading shared widget that has not been requested by a renderer
/// within this interval is offscreen and must suspend its active work.
const VISIBILITY_GRACE: Duration = Duration::from_millis(250);

/// Convert a decoder-owned BGRA frame into GPUI's render-image container.
/// GPUI uploads this byte buffer as BGRA; the image crate supplies storage,
/// not channel-order conversion.
fn render_video_frame(frame: DecodedFrame) -> Arc<RenderImage> {
    let buffer = image::ImageBuffer::from_raw(frame.width, frame.height, frame.bgra)
        .unwrap_or_else(|| image::ImageBuffer::new(frame.width, frame.height));
    let image_frame = image::Frame::new(buffer);
    Arc::new(RenderImage::new(SmallVec::from_elem(image_frame, 1)))
}

/// The media widget view. Renders inline in markdown (via the D18 seam)
/// or as a standalone panel item.
#[cfg(feature = "bench-support")]
#[derive(Clone, Debug)]
pub struct PlaybackBenchmarkSnapshot {
    pub state: PlaybackState,
    pub position: Duration,
    pub duration: Duration,
    pub has_frame: bool,
    pub suspended: bool,
    pub polling: bool,
    pub error: Option<String>,
    pub delivery: VideoDeliveryStats,
}

pub struct MediaWidget {
    reference: MediaRef,
    storage: Arc<dyn MediaStorage>,
    http_client: Arc<dyn HttpClient>,
    focus_handle: FocusHandle,
    playback_budget: Arc<PlaybackBudget>,
    audio_player: Option<Arc<AudioPlayer>>,
    video_player: Option<WidgetVideoPlayer>,
    transport: Option<Entity<TransportBar>>,
    current_frame: Option<Arc<RenderImage>>,
    image_data: Option<Arc<gpui::Image>>,
    image_load_task: Option<Task<()>>,
    playback_task: Option<Task<()>>,
    playback_loop_active: bool,
    next_playback_poll: Duration,
    /// True when an embedding surface hid this shared player. Suspension is
    /// distinct from an operator pause: it is the lifecycle signal that no
    /// hidden audio/decode polling may continue.
    suspended: bool,
    /// Set by the shared D18 registry. Directly-owned widgets are not governed
    /// by the render-heartbeat watchdog.
    visibility_managed: bool,
    last_visible_at: Instant,
    /// Set when a delayed tick finds the render heartbeat stale: the
    /// foreground was stalled (so the renderer could not refresh it), not
    /// necessarily offscreen. The deadline bounds how long playback may
    /// continue without a fresh render heartbeat; a genuinely offscreen
    /// widget still suspends once it passes. Cleared whenever the heartbeat
    /// is fresh or the widget suspends.
    visibility_recheck_deadline: Option<Instant>,
    /// Edit marks for interactive trimming: the in/out points the operator
    /// set on the transport, in playback-clock seconds. `None` until set.
    mark_in_secs: Option<f64>,
    mark_out_secs: Option<f64>,
    /// Transport state snapshot from the last tick. Used to suppress re-renders
    /// when nothing changed (paused/stopped/finished) so a visible media widget
    /// does not re-render at 30 fps forever. See `tick_playback`.
    last_transport: Option<TransportState>,
    // True while an audio file is being read off the foreground thread
    // (load_audio_file_async). Flows into the transport bar is_loading.
    audio_loading: bool,
    // True while a video stream URL is being resolved off the foreground
    // thread (load_video_stream_async). Flows into the transport bar
    // is_loading so the user sees a loading state during yt-dlp resolution.
    video_loading: bool,
    // Single-flight guard for `load_audio_file_async`: storing the latest spawn
    // here drops (cancels) any prior in-flight read, so a stale larger read
    // cannot overwrite a newer smaller one, and dropping the widget cancels the
    // outstanding read (no wasteful I/O after drop). See M3.
    audio_load_task: Option<Task<()>>,
    // Single-flight guard for `load_video_stream_async`: same pattern as
    // audio_load_task. Dropping the widget cancels the outstanding yt-dlp
    // resolution.
    video_load_task: Option<Task<()>>,
    // Request identity for remote stream resolution. Suspension and replacement
    // loads invalidate prior completions before they can open a player or start
    // hidden polling.
    video_load_generation: u64,
    /// Transport playback rate (S4): the operator's chosen `SPEED_STEPS` value,
    /// forwarded to whichever player is live. Resets to 1× on load — a fresh
    /// load constructs fresh players (a rodio `Player` per audio load, a worker
    // `VideoPlayer` per open), so the label must not outlive the player it
    /// describes.
    playback_speed: f32,
    /// Maximum stream height for platform video resolution (yt-dlp format
    /// selector). Defaults to `streaming::DEFAULT_STREAM_MAX_HEIGHT`; the
    /// media/nostr panels set it from `kask.media.stream_max_height`.
    stream_max_height: u32,
    error: Option<SharedString>,
    warning: Option<SharedString>,
    /// Ontology concept tag from the parsed block body (e.g. `omc:CreativeWork`).
    /// Drives the "Explain" affordance's tool selection
    /// (the "I" pattern). `None` on older blocks → the widget falls back to
    /// the default explain tool.
    ontology: Option<String>,
    /// Server-authoritative provenance from the parsed block body. Drives the
    /// "Explain" dispatch (re-issues the originating tool's args).
    /// `BlockProvenance::default()` on older blocks → the widget renders without
    /// the dispatch affordance.
    provenance: BlockProvenance,
    /// Stable gallery Asset identity from the parsed block body, when the
    /// publisher indexed this media. Lets "Re-open from gallery" restore
    /// the exact-path approval after it is evicted; without it, an old
    /// block has no recovery authority.
    gallery_asset_id: Option<String>,
    /// The last load failed because the path is not currently approved.
    /// Recovery is offered only in this state, never for a missing file.
    needs_gallery_reauthorization: bool,
    /// Failure from a gallery re-open attempt, surfaced beside the original
    /// error so the user sees why recovery did not complete.
    recovery_error: Option<SharedString>,
    /// A gallery re-open dispatch is in flight.
    recovery_in_flight: bool,
    /// F — inline drill-down: the explain result text shown inline once the
    /// OMC-driven explain tool completes. `None` = idle.
    explain_result: Option<String>,
    /// Visible error when an explain dispatch cannot proceed (missing invoker
    /// or tool failure). Never silently dropped (repo `.rules`).
    explain_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

// Stat + read an audio file with the 256 MiB size guard. Pure (no `self`), so it
// is safe to move into a background task; the bytes are handed back to the
// foreground thread where `load_bytes_paused` initializes rodio.
async fn fetch_remote_media(
    client: Arc<dyn HttpClient>,
    url: String,
) -> Result<Vec<u8>, SharedString> {
    let url = crate::streaming::canonical_network_url(&url)
        .map_err(|error| SharedString::from(error.to_string()))?;
    crate::streaming::validate_network_url(&url)
        .await
        .map_err(|error| SharedString::from(error.to_string()))?;
    let request = Request::get(&url)
        .follow_redirects(RedirectPolicy::NoFollow)
        .body(AsyncBody::default())
        .map_err(|error| SharedString::from(format!("invalid media request: {error}")))?;
    let mut response = client
        .send(request)
        .await
        .map_err(|error| SharedString::from(format!("public media request failed: {error}")))?;
    if response.status().is_redirection() {
        return Err(
            "public media redirects are rejected because the destination was not validated".into(),
        );
    }
    if !response.status().is_success() {
        return Err(SharedString::from(format!(
            "public media request failed with HTTP {}",
            response.status()
        )));
    }
    let mut bytes = Vec::new();
    response
        .body_mut()
        .take(crate::media_ref::MAX_INLINE_MEDIA_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| SharedString::from(format!("public media body read failed: {error}")))?;
    if bytes.len() > crate::media_ref::MAX_INLINE_MEDIA_BYTES {
        return Err(SharedString::from(format!(
            "public media exceeds {} bytes",
            crate::media_ref::MAX_INLINE_MEDIA_BYTES
        )));
    }
    Ok(bytes)
}

fn image_from_bytes(kind: MediaKind, bytes: Vec<u8>) -> Result<Arc<gpui::Image>, SharedString> {
    let format = if kind == MediaKind::Svg {
        gpui::ImageFormat::Svg
    } else {
        match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Png) => gpui::ImageFormat::Png,
            Ok(image::ImageFormat::Jpeg) => gpui::ImageFormat::Jpeg,
            Ok(image::ImageFormat::WebP) => gpui::ImageFormat::Webp,
            Ok(image::ImageFormat::Gif) => gpui::ImageFormat::Gif,
            Ok(image::ImageFormat::Bmp) => gpui::ImageFormat::Bmp,
            Ok(image::ImageFormat::Tiff) => gpui::ImageFormat::Tiff,
            Ok(image::ImageFormat::Ico) => gpui::ImageFormat::Ico,
            Ok(image::ImageFormat::Pnm) => gpui::ImageFormat::Pnm,
            Ok(other) => {
                return Err(SharedString::from(format!(
                    "unsupported public image format: {other:?}"
                )));
            }
            Err(error) => {
                return Err(SharedString::from(format!(
                    "public image format detection failed: {error}"
                )));
            }
        }
    };
    Ok(Arc::new(gpui::Image::from_bytes(format, bytes)))
}

fn read_audio_file(path: &std::path::Path) -> Result<Vec<u8>, SharedString> {
    const MAX_AUDIO_FILE_SIZE: u64 = 256 * 1024 * 1024;
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => {
            return Err(SharedString::from(format!(
                "failed to stat audio file: {error}"
            )));
        }
    };
    if metadata.len() > MAX_AUDIO_FILE_SIZE {
        return Err(SharedString::from(format!(
            "audio file too large ({} bytes, max {}); refusing to read",
            metadata.len(),
            MAX_AUDIO_FILE_SIZE
        )));
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(error) => Err(SharedString::from(format!(
            "failed to read audio file: {error}"
        ))),
    }
}

impl MediaWidget {
    pub fn new(reference: MediaRef, cx: &mut Context<Self>) -> Self {
        Self::with_storage(reference, Arc::new(PathMediaStorage::default()), cx)
    }

    /// Construct a widget from a parsed block body, carrying OMC + provenance
    /// for the "Explain" affordance. Used by `create_media_widget` so the
    /// widget gains the affordance when the block carries OMC + provenance,
    /// and falls back to transport-only display when it doesn't.
    pub fn new_with_block(
        reference: MediaRef,
        block: MediaBlockBody,
        cx: &mut Context<Self>,
    ) -> Self {
        hkask_types::render_probe::record_render(
            block.provenance.tool.clone(),
            block.provenance.span_id.clone(),
        );
        tracing::info!(
            target: "reg.widget.render",
            tool = block.provenance.tool.as_deref().unwrap_or(""),
            span_id = block.provenance.span_id.as_deref().unwrap_or(""),
            ontology = block.ontology.as_deref().unwrap_or(""),
            "REG",
        );
        let mut widget = Self::with_storage(reference, Arc::new(PathMediaStorage::default()), cx);
        widget.ontology = block.ontology;
        widget.provenance = block.provenance;
        widget.gallery_asset_id = block.gallery_asset_id;
        widget
    }

    pub fn with_storage(
        reference: MediaRef,
        storage: Arc<dyn MediaStorage>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        let mut widget = Self {
            reference,
            storage,
            http_client: cx.http_client(),
            focus_handle,
            playback_budget: Arc::new(PlaybackBudget::default()),
            audio_player: None,
            video_player: None,
            transport: None,
            current_frame: None,
            image_data: None,
            image_load_task: None,
            playback_task: None,
            playback_loop_active: false,
            next_playback_poll: DISPLAY_POLL_INTERVAL,
            suspended: false,
            visibility_managed: false,
            last_visible_at: Instant::now(),
            visibility_recheck_deadline: None,
            mark_in_secs: None,
            mark_out_secs: None,
            last_transport: None,
            audio_loading: false,
            video_loading: false,
            audio_load_task: None,
            video_load_task: None,
            video_load_generation: 0,
            playback_speed: 1.0,
            stream_max_height: crate::streaming::DEFAULT_STREAM_MAX_HEIGHT,
            error: None,
            warning: None,
            ontology: None,
            provenance: BlockProvenance::default(),
            gallery_asset_id: None,
            needs_gallery_reauthorization: false,
            recovery_error: None,
            recovery_in_flight: false,
            explain_result: None,
            explain_error: None,
            _subscriptions: Vec::new(),
        };
        widget.initialize(cx);
        widget
    }

    /// Set the maximum stream height for platform video resolution.
    ///
    /// Set the maximum stream height for platform video resolution.
    /// If a platform-video stream resolution task (`video_load_task`) is
    /// currently in flight with a different height, re-triggers resolution
    /// with the selected height (GI-126). Local opens and seeks are unaffected.
    /// `0` is treated as `1` by the format selector.
    pub fn set_stream_max_height(&mut self, max_height: u32, cx: &mut Context<Self>) {
        if self.stream_max_height == max_height {
            return;
        }
        self.stream_max_height = max_height;
        if self.video_load_task.is_some() {
            self.load(cx);
        }
    }

    fn initialize(&mut self, cx: &mut Context<Self>) {
        let kind = self.reference.kind();

        match kind {
            MediaKind::Image | MediaKind::Svg => {}
            MediaKind::Audio => {
                let player = Arc::new(AudioPlayer::with_budget(Arc::clone(&self.playback_budget)));
                self.audio_player = Some(player);
                let transport = cx.new(TransportBar::new);
                self._subscriptions.push(cx.subscribe(
                    &transport,
                    |this, _transport, event: &TransportEvent, cx| {
                        this.handle_transport_event(event, cx);
                    },
                ));
                self.transport = Some(transport);
            }
            MediaKind::Video => {
                match WidgetVideoPlayer::with_budget(Arc::clone(&self.playback_budget)) {
                    Ok(player) => self.video_player = Some(player),
                    Err(error) => {
                        self.error = Some(SharedString::from(error.to_string()));
                        return;
                    }
                }
                let transport = cx.new(TransportBar::new);
                self._subscriptions.push(cx.subscribe(
                    &transport,
                    |this, _transport, event: &TransportEvent, cx| {
                        this.handle_transport_event(event, cx);
                    },
                ));
                self.transport = Some(transport);
            }
        }
        cx.notify();
    }

    /// Apply one audio control result. Exhaustion is backpressure, not a
    /// playback failure: the player retains the command and the timer retries it.
    fn handle_audio_control(
        &mut self,
        result: anyhow::Result<Option<Duration>>,
        cx: &mut Context<Self>,
    ) -> bool {
        match result {
            Ok(Some(retry_after)) => {
                self.next_playback_poll = retry_after;
                self.start_playback_loop(cx);
                true
            }
            Ok(None) => false,
            Err(error) => {
                self.error = Some(SharedString::from(error.to_string()));
                false
            }
        }
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.warning = None;
        self.recovery_error = None;
        // A load replaces the players (fresh rodio `Player` / worker
        // `VideoPlayer`, both at rodio's default 1×) — reset the transport's
        // rate with them so the label never reports a speed the live player
        // left behind.
        self.playback_speed = 1.0;
        match self.storage.resolve(&self.reference) {
            Ok(resolved) => {
                self.needs_gallery_reauthorization = false;
                self.load_resolved(resolved, cx);
            }
            Err(error) => {
                self.needs_gallery_reauthorization = is_gallery_reauthorization_error(&error);
                self.error = Some(SharedString::from(error.to_string()));
            }
        }
        self.sync_transport_state(cx);
    }

    fn load_resolved(&mut self, resolved: ResolvedMedia, cx: &mut Context<Self>) {
        match resolved.kind {
            MediaKind::Image | MediaKind::Svg => {
                if let Some(bytes) = resolved.bytes {
                    match image_from_bytes(resolved.kind, bytes) {
                        Ok(image) => self.image_data = Some(image),
                        Err(error) => self.error = Some(error),
                    }
                } else if let Some(url) = resolved.url {
                    self.load_remote_image(url.to_string(), resolved.kind, cx);
                }
            }
            MediaKind::Audio => {
                if let Some(bytes) = resolved.bytes {
                    if let Some(player) = &self.audio_player {
                        // No unsolicited audio: load paused.
                        let result = player.load_bytes_paused(bytes);
                        self.handle_audio_control(result, cx);
                    }
                } else if let Some(path) = resolved.path {
                    self.load_audio_file_async(path, cx);
                } else if let Some(url) = resolved.url {
                    self.load_remote_audio(url.to_string(), cx);
                }
            }
            MediaKind::Video => {
                if let Some(path) = &resolved.path {
                    if let Some(player) = &mut self.video_player {
                        let accepted = player.open(path);
                        self.video_loading = accepted;
                        if accepted {
                            self.start_playback_loop(cx);
                        } else {
                            self.finish_rejected_video_open(cx);
                        }
                    }
                } else if let Some(url) = &resolved.url {
                    if let Some(path) = url.as_str().strip_prefix("file://") {
                        if let Some(player) = &mut self.video_player {
                            let accepted = player.open(std::path::Path::new(path));
                            self.video_loading = accepted;
                            if accepted {
                                self.start_playback_loop(cx);
                            } else {
                                self.finish_rejected_video_open(cx);
                            }
                        }
                    } else if url.as_str().starts_with("http://")
                        || url.as_str().starts_with("https://")
                    {
                        // Remote URL — resolve via yt-dlp if needed (for
                        // platform URLs like YouTube), then stream via
                        // FFmpeg's http/https protocol handler. Resolution
                        // runs on a background thread to avoid blocking
                        // the UI during the yt-dlp subprocess.
                        self.load_video_stream_async(url.as_str(), cx);
                    }
                } else {
                    self.error = Some(SharedString::from("resolved video has no path or URL"));
                }
            }
        }
    }

    fn load_remote_image(&mut self, url: String, kind: MediaKind, cx: &mut Context<Self>) {
        let client = self.http_client.clone();
        self.image_load_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch_remote_media(client, url)
                .await
                .and_then(|bytes| image_from_bytes(kind, bytes));
            this.update(cx, |widget, cx| {
                match result {
                    Ok(image) => widget.image_data = Some(image),
                    Err(error) => widget.error = Some(error),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn finish_audio_load(&mut self, result: Result<Vec<u8>, SharedString>, cx: &mut Context<Self>) {
        self.audio_loading = false;
        match result {
            Ok(bytes) => {
                if let Some(player) = &self.audio_player {
                    let result = player.load_bytes_paused(bytes);
                    self.handle_audio_control(result, cx);
                }
            }
            Err(error) => self.error = Some(error),
        }
        self.sync_transport_state(cx);
    }

    fn load_remote_audio(&mut self, url: String, cx: &mut Context<Self>) {
        let client = self.http_client.clone();
        self.audio_loading = true;
        self.sync_transport_state(cx);
        self.audio_load_task = Some(cx.spawn(async move |this, cx| {
            let result = fetch_remote_media(client, url).await;
            this.update(cx, |widget, cx| widget.finish_audio_load(result, cx))
                .ok();
        }));
    }

    // Read + stat an audio file off the foreground thread. The blocking I/O
    // (stat + read up to 256 MiB) runs on a background worker;
    // `load_bytes_paused` initializes rodio on the foreground thread where the
    // AudioPlayer was constructed.
    fn load_audio_file_async(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.audio_loading = true;
        self.sync_transport_state(cx);
        self.audio_load_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { read_audio_file(&path) })
                .await;
            this.update(cx, |widget, cx| widget.finish_audio_load(result, cx))
                .ok();
        }));
    }

    /// Resolve a remote video URL off the foreground thread, then hand the
    /// direct stream URL(s) to the dedicated playback worker. For direct video
    /// file URLs (mp4, webm, etc.), FFmpeg streams directly. For platform URLs
    /// (YouTube, Vimeo, etc.), `yt-dlp -g` resolves the direct stream URL(s)
    /// first — DASH sources yield separate video and audio URLs, and the
    /// player opens both so streamed video is not silent. The loading state
    /// remains visible until the worker returns the poster frame or an error.
    fn load_video_stream_async(&mut self, url: &str, cx: &mut Context<Self>) {
        self.video_load_generation = self.video_load_generation.saturating_add(1);
        let load_generation = self.video_load_generation;
        self.video_loading = true;
        self.sync_transport_state(cx);
        let url = url.to_string();
        let max_height = self.stream_max_height;
        let client = self.http_client.clone();
        let executor = cx.background_executor().clone();
        self.video_load_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let resolved = crate::streaming::resolve_stream_urls_with_height(
                        &url, max_height, &executor,
                    )
                    .await?;
                    crate::streaming::resolve_stream_redirects(&client, &url, resolved).await
                })
                .await;
            this.update(cx, |widget, cx| {
                if widget.suspended || widget.video_load_generation != load_generation {
                    return;
                }
                match result {
                    Ok(stream_urls) => {
                        widget.error = None;
                        widget.warning = stream_urls.warning.map(SharedString::from);
                        if let Some(player) = &mut widget.video_player {
                            let accepted = player
                                .open_stream(&stream_urls.video, stream_urls.audio.as_deref());
                            if accepted {
                                widget.start_playback_loop(cx);
                            } else {
                                widget.finish_rejected_video_open(cx);
                            }
                        }
                    }
                    Err(error) => {
                        widget.video_loading = false;
                        widget.error = Some(SharedString::from(error.to_string()));
                    }
                }
                widget.sync_transport_state(cx);
            })
            .ok();
        }));
    }

    fn current_transport_state(&self) -> TransportState {
        let mut state = TransportState {
            is_playing: false,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            is_loading: self.audio_loading || self.video_loading,
            speed: self.playback_speed,
        };
        if let Some(player) = &self.audio_player {
            state.is_playing = player.is_playing();
            state.position = player.position();
            state.duration = player.duration();
        }
        if let Some(player) = &self.video_player {
            state.is_playing = player.is_playing();
            state.position = player.presentation_position();
            state.duration = player.duration();
        }
        state
    }

    fn sync_transport_state(&mut self, cx: &mut Context<Self>) {
        let state = self.current_transport_state();
        self.last_transport = Some(state);
        if let Some(transport) = &self.transport {
            transport.update(cx, |transport, cx| transport.set_state(state, cx));
        }
        cx.notify();
    }

    fn start_playback_loop(&mut self, cx: &mut Context<Self>) {
        if self.playback_loop_active {
            return;
        }

        self.playback_loop_active = true;
        let next_playback_poll = self.next_playback_poll;
        let entity = cx.entity().downgrade();
        self.playback_task = Some(cx.spawn(async move |_this, cx| {
            let mut last_tick = Instant::now();
            let mut poll_interval = next_playback_poll;
            loop {
                cx.background_executor().timer(poll_interval).await;

                let (keep_going, next_poll) = match entity.update(cx, |widget, cx| {
                    let keep_going = widget.tick_playback(last_tick.elapsed(), cx);
                    last_tick = Instant::now();
                    (keep_going, widget.next_playback_poll)
                }) {
                    Ok(update) => update,
                    Err(_) => break,
                };
                if !keep_going {
                    break;
                }
                poll_interval = next_poll;
            }
            if let Some(entity) = entity.upgrade() {
                entity.update(cx, |widget, _cx| {
                    widget.playback_loop_active = false;
                });
            }
        }));
    }

    /// Drain one non-blocking playback update. Returns `true` while media is
    /// loading, playing, or waiting for budgeted foreground work. Rendering
    /// occurs only when transport state changes or a new frame arrives.
    fn tick_playback(&mut self, delta: Duration, cx: &mut Context<Self>) -> bool {
        let delivery_backpressure =
            !self.visibility_managed || self.last_visible_at.elapsed() <= VISIBILITY_GRACE;
        if let Some(player) = &self.video_player {
            player.set_delivery_backpressure(delivery_backpressure);
        }
        self.next_playback_poll = DISPLAY_POLL_INTERVAL;
        if self.visibility_managed && self.last_visible_at.elapsed() > VISIBILITY_GRACE {
            // A tick delayed past the grace window is itself evidence that
            // the foreground could not render — the heartbeat is starved by
            // a busy UI, not by the widget being offscreen. Give the renderer
            // a bounded recheck window before suspending. A genuinely
            // offscreen widget receives no render either, so it still
            // suspends once the window passes.
            if let Some(deadline) = self.visibility_recheck_deadline {
                if Instant::now() < deadline {
                    cx.notify();
                    return true;
                }
            } else if delta > VISIBILITY_GRACE {
                self.visibility_recheck_deadline = Some(Instant::now() + VISIBILITY_GRACE);
                cx.notify();
                return true;
            }
            self.suspend(cx);
            return false;
        }
        self.visibility_recheck_deadline = None;
        let mut transport_state = self.last_transport.unwrap_or(TransportState {
            is_playing: false,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            is_loading: false,
            speed: self.playback_speed,
        });
        transport_state.is_loading = self.audio_loading || self.video_loading;
        transport_state.speed = self.playback_speed;
        let mut frame_decoded = false;
        let mut playback_retry = false;

        if let Some(player) = &self.audio_player {
            match player.poll() {
                Ok(AudioPoll::Snapshot(snapshot)) => {
                    transport_state.is_playing = snapshot.is_playing;
                    transport_state.position = snapshot.position;
                    transport_state.duration = snapshot.duration;
                }
                Ok(AudioPoll::RetryAfter(retry_after)) => {
                    self.next_playback_poll = retry_after;
                    playback_retry = true;
                }
                Err(error) => {
                    self.error = Some(SharedString::from(error.to_string()));
                }
            }
        }

        if let Some(player) = &mut self.video_player {
            let poll = player.poll();
            if let Some(retry_after) = poll.retry_after {
                self.next_playback_poll = retry_after;
                playback_retry = true;
            }
            if let Some(frame) = poll.frame {
                self.current_frame = Some(render_video_frame(frame));
                frame_decoded = true;
            }
            for event in poll.events {
                match event {
                    VideoPlaybackEvent::Opened
                    | VideoPlaybackEvent::Seeked
                    | VideoPlaybackEvent::Completed => {
                        self.video_loading = false;
                    }
                    VideoPlaybackEvent::Failed(error) => {
                        self.video_loading = false;
                        self.error = Some(SharedString::from(format!(
                            "video playback failed: {error}"
                        )));
                    }
                }
            }
            transport_state.is_loading = self.audio_loading || self.video_loading;
            transport_state.is_playing = player.is_playing();
            transport_state.position = player.presentation_position();
            transport_state.duration = player.duration();
        }

        // No loaded player → nothing to play or poll; stop the loop.
        if self.audio_player.is_none() && self.video_player.is_none() {
            return false;
        }

        // Re-render only when something visible changed: a new video frame,
        // or a transport state transition (play/pause/seek/finish).
        let changed = frame_decoded || self.last_transport.as_ref() != Some(&transport_state);
        self.last_transport = Some(transport_state);
        if changed {
            if let Some(transport) = &self.transport {
                transport.update(cx, |transport, cx| {
                    transport.set_state(transport_state, cx);
                });
            }
            cx.notify();
        }

        let video_pending = self
            .video_player
            .as_mut()
            .is_some_and(WidgetVideoPlayer::has_pending_commands);
        transport_state.is_loading || transport_state.is_playing || playback_retry || video_pending
    }

    fn finish_rejected_video_open(&mut self, cx: &mut Context<Self>) {
        self.video_loading = false;
        let keep_polling = self.tick_playback(Duration::ZERO, cx);
        let pending = self
            .video_player
            .as_mut()
            .is_some_and(WidgetVideoPlayer::has_pending_commands);
        if keep_polling || pending {
            self.start_playback_loop(cx);
        } else {
            self.playback_task = None;
            self.playback_loop_active = false;
        }
    }

    /// expect: Hidden media produces no audio, decode playback, or foreground polling.
    /// [P1] Motivating: Switching surfaces cannot leave a ghost player running.
    /// pre: the widget may be loading, paused, playing, completed, or failed.
    /// post: loaded audio/video is paused and the playback timer task is cancelled; media and edit marks remain loaded.
    pub fn suspend(&mut self, cx: &mut Context<Self>) {
        self.suspended = true;
        self.visibility_recheck_deadline = None;
        if let Some(player) = &self.audio_player {
            player.suspend();
        }
        if let Some(player) = &mut self.video_player {
            player.set_delivery_backpressure(false);
            player.suspend();
        }
        self.video_load_generation = self.video_load_generation.saturating_add(1);
        self.video_load_task = None;
        self.video_loading = false;
        self.playback_task = None;
        self.playback_loop_active = false;
        self.sync_transport_state(cx);
    }

    /// Mark a shared widget as requested by a visible embedding. Active work
    /// self-suspends when this heartbeat stops; paused media retains only its
    /// bounded UI state.
    pub fn mark_visible(&mut self, cx: &mut Context<Self>) {
        self.visibility_managed = true;
        self.last_visible_at = Instant::now();
        self.visibility_recheck_deadline = None;
        if let Some(player) = &self.video_player {
            player.set_delivery_backpressure(true);
        }
        self.activate(cx);
    }

    /// Reactivate a shared widget when a visible embedding requests it.
    /// Loaded media stays paused; an interrupted initial load restarts so a
    /// hidden panel cannot strand a visible inline player at Loading/0:00.
    pub fn activate(&mut self, cx: &mut Context<Self>) {
        if !self.suspended {
            return;
        }
        self.suspended = false;
        let mut audio_retry = false;
        if let Some(player) = &self.audio_player {
            match player.poll() {
                Ok(AudioPoll::Snapshot(_)) => {}
                Ok(AudioPoll::RetryAfter(retry_after)) => {
                    self.next_playback_poll = retry_after;
                    audio_retry = true;
                }
                Err(error) => self.error = Some(SharedString::from(error.to_string())),
            }
        }
        let needs_reload = match self.reference.kind() {
            MediaKind::Video => self.current_frame.is_none() && self.error.is_none(),
            MediaKind::Audio => {
                self.audio_player
                    .as_ref()
                    .is_some_and(|player| player.duration().is_zero())
                    && self.error.is_none()
            }
            _ => false,
        };
        if needs_reload {
            self.load(cx);
        } else {
            self.sync_transport_state(cx);
        }
        if audio_retry {
            self.start_playback_loop(cx);
        }
    }

    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    fn handle_transport_event(&mut self, event: &TransportEvent, cx: &mut Context<Self>) {
        match event {
            TransportEvent::TogglePlay => {
                self.suspended = false;
                let mut audio_retry = false;
                if let Some(player) = &self.audio_player {
                    let result = player.toggle();
                    audio_retry = self.handle_audio_control(result, cx);
                }
                if let Some(player) = &mut self.video_player {
                    if player.is_playing() {
                        player.pause();
                    } else {
                        player.play();
                    }
                }
                let is_playing = self
                    .audio_player
                    .as_ref()
                    .is_some_and(|player| player.is_playing())
                    || self
                        .video_player
                        .as_ref()
                        .is_some_and(WidgetVideoPlayer::is_playing);
                let video_retry = self
                    .video_player
                    .as_mut()
                    .is_some_and(WidgetVideoPlayer::has_pending_commands);
                let audio_pending = self
                    .audio_player
                    .as_ref()
                    .is_some_and(|player| player.has_pending_commands());
                if is_playing || audio_retry || audio_pending || video_retry {
                    self.start_playback_loop(cx);
                } else {
                    self.playback_task = None;
                    self.playback_loop_active = false;
                }
            }
            TransportEvent::Seek(fraction) => {
                self.suspended = false;
                let mut audio_retry = false;
                if let Some(player) = &self.audio_player {
                    let result = player.seek_fraction(*fraction);
                    audio_retry = self.handle_audio_control(result, cx);
                }
                let video_seek = if let Some(player) = &mut self.video_player {
                    let duration = player.duration();
                    player.seek(Duration::from_secs_f32(duration.as_secs_f32() * fraction));
                    true
                } else {
                    false
                };
                let audio_pending = self
                    .audio_player
                    .as_ref()
                    .is_some_and(|player| player.has_pending_commands());
                if video_seek || audio_retry || audio_pending {
                    if video_seek {
                        self.video_loading = true;
                    }
                    self.start_playback_loop(cx);
                }
            }

            TransportEvent::Stop => {
                self.suspended = false;
                let mut audio_retry = false;
                if let Some(player) = &self.audio_player {
                    let result = player.stop();
                    audio_retry = self.handle_audio_control(result, cx);
                }
                if let Some(player) = &mut self.video_player {
                    player.stop();
                }
                let video_retry = self
                    .video_player
                    .as_mut()
                    .is_some_and(WidgetVideoPlayer::has_pending_commands);
                let audio_pending = self
                    .audio_player
                    .as_ref()
                    .is_some_and(|player| player.has_pending_commands());
                if !audio_retry && !audio_pending && !video_retry {
                    self.playback_task = None;
                    self.playback_loop_active = false;
                }
            }

            TransportEvent::CycleSpeed => {
                self.suspended = false;
                let mut audio_retry = false;
                let mut speed_accepted = true;
                let next = next_speed(self.playback_speed);
                if let Some(player) = &self.audio_player {
                    let result = player.set_speed(next);
                    speed_accepted = result.is_ok();
                    audio_retry = self.handle_audio_control(result, cx);
                }
                if let Some(player) = &mut self.video_player {
                    speed_accepted &= player.set_speed(next);
                }
                if speed_accepted {
                    self.playback_speed = next;
                }
                let video_retry = self
                    .video_player
                    .as_mut()
                    .is_some_and(WidgetVideoPlayer::has_pending_commands);
                let audio_pending = self
                    .audio_player
                    .as_ref()
                    .is_some_and(|player| player.has_pending_commands());
                if audio_retry || audio_pending || video_retry {
                    self.start_playback_loop(cx);
                }
            }
        }
        self.sync_transport_state(cx);
    }

    /// F — inline drill-down handler (the "Explain" affordance). Dispatches
    /// the OMC-aware explain tool via the governed `shared_tool_invoker()`
    /// (OCAP/gas-budgeted in production via `McpRuntime`). The OMC concept
    /// drives the tool selection (the "I" pattern — ontology-bounded
    /// affordances):
    /// - `omc:Scene` / `omc:Asset` → `gallery_analyze`
    /// - others (CreativeWork, Version, MediaSource, …) → `describe_image`
    ///
    /// Surfaced states (never silent per repo `.rules`):
    /// - `hkask_tool_invoker::NOT_WIRED_MESSAGE` when `shared_tool_invoker()` returns `None`.
    /// - The tool's own error string when dispatch fails.
    fn on_explain_click(&mut self, cx: &mut Context<Self>) {
        let invoker = match shared_tool_invoker() {
            None => {
                self.explain_error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string());
                self.explain_result = None;
                cx.notify();
                return;
            }
            Some(invoker) => invoker,
        };
        // The "I" pattern: OMC concept drives the explain tool.
        let ontology_tag = self.ontology.as_deref().unwrap_or("");
        let tool = explain_tool_for(ontology_tag);
        // Build strict schema-compliant args for the explain tool — both
        // `describe_image` and `gallery_analyze` enforce `deny_unknown_fields`,
        // so raw `provenance.args` must never be forwarded verbatim.
        let args = match tool {
            "gallery_analyze" => {
                if let Some(indices) = self
                    .provenance
                    .args
                    .get("image_indices")
                    .and_then(serde_json::Value::as_array)
                    .filter(|arr| !arr.is_empty() && arr.iter().all(serde_json::Value::is_u64))
                {
                    serde_json::json!({
                        "mode": "selection",
                        "image_indices": indices,
                    })
                } else {
                    serde_json::json!({ "mode": "new" })
                }
            }
            _ => serde_json::json!({ "image_url": self.reference.src() }),
        };
        self.explain_error = None;
        self.explain_result = None;
        let task = invoker.invoke_tool(hkask_media::wire::MEDIA_SERVER, tool, args);
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                match outcome {
                    Ok(text) => {
                        this.explain_result = Some(text);
                        this.explain_error = None;
                    }
                    Err(error) => {
                        this.explain_error = Some(error.message());
                        this.explain_result = None;
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    /// Recover an evicted gallery authorization through the gallery's stable
    /// asset identity. The assistant-authored `src` never grants authority;
    /// the path comes from a fresh `gallery_asset_detail` result and is then
    /// approved through the same exact-path boundary a gallery listing uses.
    fn on_reopen_from_gallery(&mut self, cx: &mut Context<Self>) {
        if self.recovery_in_flight {
            return;
        }
        let Some(asset_id) = self.gallery_asset_id.clone() else {
            self.recovery_error = Some(SharedString::from(
                "This media block has no gallery identity. Open the gallery and re-open the item there.",
            ));
            cx.notify();
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            self.recovery_error = Some(SharedString::from(hkask_tool_invoker::NOT_WIRED_MESSAGE));
            cx.notify();
            return;
        };
        self.recovery_in_flight = true;
        self.recovery_error = None;
        cx.notify();
        let task = invoker.invoke_tool(
            hkask_media::wire::MEDIA_SERVER,
            "gallery_asset_detail",
            serde_json::json!({ "image_id": asset_id }),
        );
        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.recovery_in_flight = false;
                match outcome {
                    Ok(text) => match gallery_asset_path(&text) {
                        Ok(path) => match approve_gallery_media_path(&path) {
                            Ok(()) => {
                                this.recovery_error = None;
                                this.load(cx);
                            }
                            Err(error) => {
                                this.recovery_error = Some(SharedString::from(format!(
                                    "The gallery still lists this item, but its file cannot be authorized: {error}"
                                )));
                            }
                        },
                        Err(error) => this.recovery_error = Some(SharedString::from(error.to_string())),
                    },
                    Err(error) => {
                        this.recovery_error = Some(SharedString::from(format!(
                            "Re-opening from the gallery failed: {}",
                            error.message()
                        )));
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    #[cfg(feature = "bench-support")]
    pub fn benchmark_start_playback(&mut self, cx: &mut Context<Self>) {
        if self
            .video_player
            .as_ref()
            .is_some_and(|player| !player.is_playing())
        {
            self.handle_transport_event(&TransportEvent::TogglePlay, cx);
        }
    }

    #[cfg(feature = "bench-support")]
    #[must_use]
    pub fn benchmark_snapshot(&self) -> Option<PlaybackBenchmarkSnapshot> {
        let player = self.video_player.as_ref()?;
        Some(PlaybackBenchmarkSnapshot {
            state: player.playback_state(),
            position: player.presentation_position(),
            duration: player.duration(),
            has_frame: self.current_frame.is_some(),
            suspended: self.suspended,
            polling: self.playback_loop_active,
            error: self.error.as_ref().map(ToString::to_string),
            delivery: player.delivery_stats(),
        })
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
enum GalleryAssetPathError {
    #[error("The gallery returned malformed object data.")]
    MalformedObject,
    #[error("The gallery no longer has this media item.")]
    MissingItem,
}

/// Extract the authoritative file path from a `gallery_asset_detail` tool
/// result. The gallery's record is the only acceptable source of a recovery
/// path — the media block's own `src` never is.
fn gallery_asset_path(text: &str) -> Result<PathBuf, GalleryAssetPathError> {
    let value = hkask_types::tool_response::parse_tool_response(text)
        .filter(serde_json::Value::is_object)
        .ok_or(GalleryAssetPathError::MalformedObject)?;
    value
        .get("image")
        .and_then(|image| image.get("path"))
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from)
        .ok_or(GalleryAssetPathError::MissingItem)
}

impl Focusable for MediaWidget {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::Render for MediaWidget {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.visibility_managed {
            self.last_visible_at = Instant::now();
        }
        let theme = cx.theme();

        // A load/decode failure renders as a compact, dismissible status
        // line — never a full-viewport takeover. The operator reported the
        // old full-pane error burying the transcript text and every
        // navigation affordance (a dead end); Dismiss clears the error so
        // the surrounding surface (transcript text, back button) is usable.
        let main_content = if let Some(message) = &self.error {
            let mut row = div()
                .p_2()
                .flex()
                .flex_wrap()
                .gap_2()
                .text_xs()
                .child(SharedString::from(format!("Media error: {message}")))
                .child(
                    div()
                        .id("media-widget-dismiss-error")
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(SharedString::from("Dismiss"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.error = None;
                            cx.notify();
                        })),
                );
            if self.needs_gallery_reauthorization && self.gallery_asset_id.is_some() {
                let label = if self.recovery_in_flight {
                    "Re-opening…"
                } else {
                    "Re-open from gallery"
                };
                row = row.child(
                    div()
                        .id("media-widget-reopen-gallery")
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().colors().element_hover))
                        .child(SharedString::from(label))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.on_reopen_from_gallery(cx);
                        })),
                );
            }
            if let Some(recovery_error) = &self.recovery_error {
                row = row.child(SharedString::from(format!("Recovery: {recovery_error}")));
            }
            row.into_any_element()
        } else {
            {
                let src = SharedString::from(self.reference.src());
                match self.reference.kind() {
                    MediaKind::Image | MediaKind::Svg => {
                        // Same floor discipline as the video area below: usable-
                        // height floors belong to the embedding site
                        // (block_renderer holds the content-flow floor);
                        // definite-height panes shrink this area freely.
                        let mut container = div().flex_1().min_h_0();
                        if let Some(image) = self.image_data.clone() {
                            // max_h_full: img.rs injects the intrinsic aspect
                            // ratio into the style when none is set, and that
                            // derivation overrides the height percentage — a
                            // tall image overflows a short definite pane the
                            // same way a video frame did (the video arm's fix,
                            // pinned by `transcript_row_fits_frame_and_transport`).
                            container = container.child(
                                img(ImageSource::from(image))
                                    .size_full()
                                    .max_h_full()
                                    .object_fit(ObjectFit::Contain),
                            );
                        } else {
                            container = container
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(SharedString::from("Loading public media…"));
                        }
                        container.into_any_element()
                    }
                    MediaKind::Audio => {
                        let transport = self.transport.clone();
                        let mut container = div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_2()
                            .p_3()
                            .border_1()
                            .border_color(theme.colors().border)
                            .rounded_md()
                            .child(
                                div()
                                    .text_sm()
                                    .child(SharedString::from(format!("Audio: {src}"))),
                            );
                        if let Some(transport) = transport {
                            container = container.child(transport);
                        }
                        container.into_any_element()
                    }
                    MediaKind::Video => {
                        let transport = self.transport.clone();
                        let frame = self.current_frame.clone();
                        let mut container = div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap_1()
                            .border_1()
                            .border_color(theme.colors().border)
                            .rounded_md()
                            .overflow_hidden();

                        let mut video_area = div()
                            .id("media-video-area")
                            // Test-support hook: exposes this element's laid-out
                            // bounds to layout ground-truth tests (noop in
                            // release builds).
                            .debug_selector(|| "media-video-area".into())
                            // min_h_0, never a min_h floor: usable-height
                            // floors belong to the embedding site
                            // (block_renderer holds the content-flow floor),
                            // and a definite-height pane shrinks the widget
                            // freely — operator report 2026-11-04: a 120px
                            // floor here pushed the transport (play/stop +
                            // seek slider) past the pane's clipped bottom, so
                            // the workspace player lost its slider entirely
                            // while the same shared widget kept it in the
                            // chat flow. In content flow the decoded frame's
                            // aspect derivation against the definite width
                            // (img.rs) holds the video open without a floor.
                            .flex_1()
                            .min_h_0()
                            .bg(theme.colors().editor_background);

                        if let Some(frame) = frame {
                            // size_full + max_h_full + Contain against the
                            // flex_1 parent's definite height: the frame
                            // scales to fit the pane in both dimensions.
                            // (A fraction width alone does NOT trigger
                            // gpui's img auto-height derivation — that
                            // only fires for `Definite(Absolute)` widths,
                            // img.rs — so w_full here left the frame at its
                            // natural 480px height, unscaled. The max_h_full
                            // clamp is load-bearing for SHORT definite hosts:
                            // img.rs injects the frame's intrinsic aspect
                            // ratio into the style whenever none is set, and
                            // that derivation overrides the height
                            // percentage — without the clamp a 16:9 frame
                            // laid out 449px tall inside a 100px area
                            // (operator report 2026-11-06: the transcript
                            // row showed the top third of the image with the
                            // transport clipped past the row), pinned by
                            // `transcript_row_fits_frame_and_transport`. In
                            // the content flow the percentage max is inert —
                            // the aspect derivation against the definite
                            // flow width still holds the video open there.)
                            video_area = video_area.child(
                                img(ImageSource::Render(frame))
                                    .size_full()
                                    .max_h_full()
                                    .object_fit(ObjectFit::Contain)
                                    // Test-support hook: exposes the frame
                                    // element's laid-out bounds to layout
                                    // ground-truth tests (noop in release).
                                    .debug_selector(|| "media-video-frame".into()),
                            );
                        } else {
                            video_area = video_area
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(SharedString::from("Video"));
                        }

                        container = container.child(video_area);
                        if let Some(transport) = transport {
                            container = container.child(transport);
                        }
                        container.into_any_element()
                    }
                }
            }
        };

        div()
            .id("media-widget")
            .track_focus(&self.focus_handle)
            // Test-support hook: exposes the widget's laid-out bounds to
            // layout ground-truth tests (noop in release builds).
            .debug_selector(|| "media-widget".into())
            .size_full()
            // The usable-height floor no longer lives on the widget: this
            // is a shared per-asset entity rendered by BOTH the viewer's
            // definite-height panes and the conversation's content flow,
            // so a render-site floor on the entity cannot differ per
            // embedding. The content-flow embedder holds the floor
            // (`hkask_viz_core::block_renderer`); definite-height panes
            // shrink the widget freely and the panel's content container
            // clips as the backstop (the close-transcript overlap,
            // 2026-11-04: the 240px floor painted the transport 228px past
            // a 24px content area, pinned by
            // `closing_transcript_leaves_widget_inside_pane`).
            // Flex column so the main content's flex_1 resolves against a
            // definite height — the root's size_full is definite only when
            // the embedding pane provides one (the viewer's Media tab does;
            // scrollable containers do not).
            .flex()
            .flex_col()
            .child(main_content)
            .when_some(self.warning.clone(), |element, warning| {
                element.child(
                    div()
                        .px_3()
                        .py_1()
                        .text_xs()
                        .text_color(cx.theme().colors().text_muted)
                        .child(SharedString::from(format!("Media warning: {warning}"))),
                )
            })
            .children(self.render_affordances(cx))
    }
}

impl MediaWidget {
    /// The surfaced load-error message, if any — the embedding sites'
    /// layout gate. A failed load renders as a compact status line, so the
    /// content-flow embedder (`block_renderer`) suppresses its
    /// usable-height floor while an error is shown: a floor under an error
    /// would bury the surrounding surface (operator report 2026-10-28).
    #[must_use]
    pub fn error_message(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The current playback-clock position in seconds. For audio the
    /// player is eagerly constructed, so the audio arm reports `Some(0.0)`
    /// before a load completes or after a load error — callers gate on the
    /// load outcome, not on `None`. The one position accessor for both
    /// media kinds: the transcript pane's follow-along source and the edit
    /// toolbar's marks/position source (2026-10-27 unification — it
    /// replaced the video-only accessor, which could not mark audio).
    #[must_use]
    pub fn transport_position_secs(&self) -> Option<f64> {
        if let Some(player) = &self.audio_player {
            return Some(player.position().as_secs_f64());
        }
        self.video_player
            .as_ref()
            .map(|player| player.presentation_position().as_secs_f64())
    }

    /// Whether the loaded media is actively playing — the pane's
    /// follow-along gate (D3: the position poll runs only while playing).
    #[must_use]
    pub fn is_transport_playing(&self) -> bool {
        self.current_transport_state().is_playing
    }

    /// Whether the loaded media has reached natural end-of-stream.
    #[must_use]
    pub fn is_transport_finished(&self) -> bool {
        if let Some(player) = &self.audio_player {
            return player.is_finished();
        }
        self.video_player
            .as_ref()
            .is_some_and(|player| player.is_finished())
    }

    /// Pause playback on whichever transport (audio or video) is loaded.
    pub fn pause_transport(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = &self.audio_player {
            let result = player.pause();
            self.handle_audio_control(result, cx);
        }
        if let Some(player) = &mut self.video_player
            && player.is_playing()
        {
            player.pause();
            self.sync_transport_state(cx);
            cx.notify();
        }
    }

    /// Seek playback to an absolute time in seconds across whichever media is
    /// loaded, mirroring the transport seek arms for both the audio and video
    /// players; the target clamps to a known duration; non-finite targets
    /// (NaN, ±inf) are ignored — NaN poisons the clamp and ±inf panics
    /// `Duration::from_secs_f64` on the foreground thread (2026-10-26
    /// review). The transcript pane's click-to-seek entry point
    /// (transcript-bench plan S2); the transport slider path is unchanged.
    /// Both arms carry discriminating position-landing tests (video: the
    /// exact sought frame; audio: a backward jump impossible under natural
    /// playback).
    pub fn seek_to_secs(&mut self, secs: f64, cx: &mut Context<Self>) {
        if !secs.is_finite() {
            return;
        }
        self.suspended = false;
        if let Some(player) = &self.audio_player {
            let target = clamp_seek_target(secs, player.duration());
            let result = player.seek(Duration::from_secs_f64(target));
            self.handle_audio_control(result, cx);
        }
        let video_seek = if let Some(player) = &mut self.video_player {
            let target = clamp_seek_target(secs, player.duration());
            player.seek(Duration::from_secs_f64(target));
            true
        } else {
            false
        };
        if video_seek {
            self.video_loading = true;
            self.start_playback_loop(cx);
        }
        self.sync_transport_state(cx);
    }

    /// The asset src this widget plays (path or URL) — the input for
    /// `video_clip` / `video_concat` dispatches from the viewer.
    #[must_use]
    pub fn src(&self) -> &str {
        self.reference.src()
    }

    /// Mark the current playback position as the trim in-point.
    pub fn mark_in(&mut self, cx: &mut Context<Self>) {
        if let Some(position) = self.transport_position_secs() {
            self.mark_in_secs = Some(position);
            cx.notify();
        }
    }

    /// Mark the current playback position as the trim out-point.
    pub fn mark_out(&mut self, cx: &mut Context<Self>) {
        if let Some(position) = self.transport_position_secs() {
            self.mark_out_secs = Some(position);
            cx.notify();
        }
    }

    /// Clear both trim marks.
    pub fn clear_marks(&mut self, cx: &mut Context<Self>) {
        self.mark_in_secs = None;
        self.mark_out_secs = None;
        cx.notify();
    }

    /// The trim range as `(in, out)` seconds once both marks are set and
    /// ordered. `None` while incomplete or inverted — the caller must not
    /// dispatch `video_clip` with an invalid range (the server would reject
    /// it, but the button should not offer a no-op).
    #[must_use]
    pub fn trim_range(&self) -> Option<(f64, f64)> {
        match (self.mark_in_secs, self.mark_out_secs) {
            (Some(in_secs), Some(out_secs)) if in_secs < out_secs => Some((in_secs, out_secs)),
            _ => None,
        }
    }

    /// Toolbar display state: the playback position label, the marks label,
    /// and whether the trim range is dispatchable.
    #[must_use]
    pub fn edit_state_labels(&self) -> (gpui::SharedString, gpui::SharedString, bool) {
        let position = self
            .transport_position_secs()
            .map(|secs| format!("{secs:.1}s"))
            .unwrap_or_else(|| "—".to_string());
        let marks = match (self.mark_in_secs, self.mark_out_secs) {
            (Some(in_secs), Some(out_secs)) => format!("in {in_secs:.1}s out {out_secs:.1}s"),
            (Some(in_secs), None) => format!("in {in_secs:.1}s out —"),
            (None, Some(out_secs)) => format!("in — out {out_secs:.1}s"),
            (None, None) => "no marks".to_string(),
        };
        (position.into(), marks.into(), self.trim_range().is_some())
    }

    /// Render the OMC-driven affordance bar (Explain) when the block carries
    /// dispatchable provenance. Blocks without provenance render only the
    /// media + transport (no affordances) — the additive contract.
    fn render_affordances(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Only render affordances when the block carries dispatchable provenance
        // (tool + server present). Older blocks without provenance render
        // transport-only — the additive contract.
        if !self.provenance.is_dispatchable() {
            return Vec::new();
        }
        let mut elements = Vec::new();
        let mut bar = h_flex()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(cx.theme().colors().border)
            .child(
                div()
                    .id("media-explain")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.on_explain_click(cx);
                    }))
                    .child(
                        Label::new("Explain")
                            .size(LabelSize::XSmall)
                            .color(Color::Accent),
                    ),
            );
        // Surface the explain result inline when present.
        if let Some(result) = &self.explain_result {
            let truncated = truncate_explain_result(result);
            bar = bar.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().colors().text_muted)
                    .child(SharedString::from(truncated)),
            );
        }
        // Surface the explain error visibly when present.
        if let Some(error) = &self.explain_error {
            bar = bar.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().colors().text)
                    .child(SharedString::from(format!("Explain error: {error}"))),
            );
        }
        elements.push(bar.into_any_element());
        elements
    }
}

/// Clamp a seek target to `[0, duration]` when the duration is known, else
/// to `[0, ∞)`. Word-start callers pass in-range times by construction; the
/// clamp keeps a stray overshoot from seeking past the end of the media.
fn clamp_seek_target(secs: f64, duration: Duration) -> f64 {
    let duration_secs = duration.as_secs_f64();
    if duration_secs > 0.0 {
        secs.clamp(0.0, duration_secs)
    } else {
        secs.max(0.0)
    }
}

/// Truncate the explain result for inline display. The full result stays in
/// the agent conversation as the durable record; the widget only shows a
/// compact truncation for at-a-glance context.
fn truncate_explain_result(result: &str) -> String {
    const MAX_CHARS: usize = 280;
    if result.chars().count() <= MAX_CHARS {
        return result.to_string();
    }
    let truncated: String = result.chars().take(MAX_CHARS).collect();
    format!("{truncated}…")
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod layout_tests;
