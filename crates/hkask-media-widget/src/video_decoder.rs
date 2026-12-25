//! Video decoding and playback: FFmpeg decode → BGRA frames for GPUI, with
//! synchronized audio via rodio.
//!
//! The video path decodes the best video stream to **BGRA** (GPUI's
//! `RenderImage` upload format — its own asset loader converts RGBA→BGRA at
//! `img.rs`, so frames built directly for `RenderImage` must already be
//! BGRA; feeding RGBA swaps red and blue).
//!
//! The audio path owns a **separate FFmpeg input context**. For local files
//! and progressive stream URLs, that input is the same source as the video
//! (opened twice — FFmpeg handles multiple contexts on one source). For
//! DASH-only sources (most modern YouTube), the resolver hands back a
//! separate audio-only URL and the audio input opens that — a single
//! video-only URL would play silent video. Audio is decoded, resampled to
//! packed f32 stereo 48 kHz via libswresample, and queued on a rodio `Player`
//! as the playback clock advances, keeping the streams aligned.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::transport::media_elapsed;

/// One decoded video frame in BGRA byte order, row-major, 4 bytes/pixel.
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub presentation_time: Duration,
}

/// Playback state for the transport bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
    Finished,
}

/// One decoder observation. End-of-stream is a normal terminal outcome, not
/// an error; callers use it to close the playback loop without warning.
#[cfg(feature = "video")]
enum DecodeOutcome {
    Frame(DecodedFrame),
    Pending,
    EndOfStream,
    RetryAfter(Duration),
}

pub(crate) enum PlaybackAdvance {
    Decoded(Option<DecodedFrame>),
    #[cfg(feature = "video")]
    RetryAfter(Duration),
}

#[cfg(all(feature = "video", test))]
impl PlaybackAdvance {
    fn into_frame(self) -> Option<DecodedFrame> {
        match self {
            Self::Decoded(frame) => frame,
            #[cfg(feature = "video")]
            Self::RetryAfter(delay) => panic!("unexpected playback retry after {delay:?}"),
        }
    }
}

#[cfg(feature = "video")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RateChange {
    Applied,
    Pending,
}

/// How far ahead of the playback clock audio is queued. Rodio consumes at
/// real time; a small lead absorbs demux jitter without growing unbounded.
#[cfg(feature = "video")]
const AUDIO_LEAD: Duration = Duration::from_millis(300);
/// Decode polling needs headroom beneath both 30/60 fps source deadlines and
/// decoder work. Source PTS, not this cadence, decides when a frame is due.
const DECODE_POLL_INTERVAL: Duration = Duration::from_millis(4);
/// Foreground observation follows GPUI's 120 Hz frame cadence; rendering still
/// occurs only when the worker publishes a new source frame or state change.
pub(crate) const DISPLAY_POLL_INTERVAL: Duration = Duration::from_millis(8);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackWork {
    Command,
    Open,
    Seek,

    #[cfg(any(feature = "video", test))]
    PacketRead,
    #[cfg(feature = "video")]
    PacketSend,
    #[cfg(feature = "video")]
    FrameReceive,
    #[cfg(any(feature = "video", test))]
    FrameScale,
    #[cfg(any(feature = "video", test))]
    FrameCopy,
    #[cfg(any(feature = "video", test))]
    AudioResample,
    #[cfg(feature = "video")]
    AudioSampleCopy,
    #[cfg(feature = "video")]
    AudioAppend,
    WorkerSnapshot,
    ForegroundFrame,
    ForegroundEvent,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackBudgetConfig {
    pub cap: u64,
    pub window: Duration,
    pub open_cost: u64,
    pub seek_cost: u64,
}

/// Provisional cooperative scheduling values, not calibrated CPU-time limits.
/// Target-hardware measurements and operator approval are required before these
/// numbers can be treated as a production capacity plan.
impl Default for PlaybackBudgetConfig {
    fn default() -> Self {
        Self {
            cap: 16,
            window: DECODE_POLL_INTERVAL,
            open_cost: 8,
            seek_cost: 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PlaybackBudgetError {
    #[cfg(test)]
    #[error(
        "playback budget requires nonzero cap, window, and command costs, with cap covering open and seek"
    )]
    InvalidConfig,
    #[error("playback command permit was not admitted for the required work")]
    InvalidPermit,
    #[error("playback work budget exhausted; retry after {retry_after:?}")]
    Exhausted { retry_after: Duration },
}

type PlaybackClock = dyn Fn() -> Instant + Send + Sync + 'static;

/// Cooperative allowance for application-originated playback operations.
/// External FFmpeg and rodio threads are not metered; this is not a hard CPU-time cap.
pub(crate) struct PlaybackBudget {
    config: PlaybackBudgetConfig,
    clock: std::sync::Arc<PlaybackClock>,
    state: parking_lot::Mutex<PlaybackBudgetState>,
}

struct PlaybackBudgetState {
    window_started: Instant,
    remaining: u64,
}

impl Default for PlaybackBudget {
    fn default() -> Self {
        Self::from_valid_config(PlaybackBudgetConfig::default(), Arc::new(Instant::now))
    }
}

impl PlaybackBudget {
    #[cfg(test)]
    pub(crate) fn new(config: PlaybackBudgetConfig) -> Result<Self, PlaybackBudgetError> {
        Self::with_clock(config, Instant::now)
    }

    #[cfg(test)]
    pub(crate) fn with_clock(
        config: PlaybackBudgetConfig,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Result<Self, PlaybackBudgetError> {
        if config.cap == 0
            || config.window.is_zero()
            || config.open_cost == 0
            || config.seek_cost == 0
            || config.cap < config.open_cost.max(config.seek_cost)
        {
            return Err(PlaybackBudgetError::InvalidConfig);
        }
        Ok(Self::from_valid_config(config, std::sync::Arc::new(clock)))
    }

    fn from_valid_config(
        config: PlaybackBudgetConfig,
        clock: std::sync::Arc<PlaybackClock>,
    ) -> Self {
        let window_started = clock();
        Self {
            state: parking_lot::Mutex::new(PlaybackBudgetState {
                window_started,
                remaining: config.cap,
            }),
            config,
            clock,
        }
    }

    pub(crate) fn now(&self) -> Instant {
        (self.clock)()
    }

    /// Admit one whole command. The private permit proves the charge was paid;
    /// nested open/seek work must carry it instead of bypassing metering.
    pub(crate) fn admit(&self, work: PlaybackWork) -> Result<PlaybackPermit, PlaybackBudgetError> {
        self.charge(work)?;
        Ok(PlaybackPermit {
            admitted: true,
            work,
        })
    }

    pub(crate) fn charge(&self, work: PlaybackWork) -> Result<(), PlaybackBudgetError> {
        let cost = match work {
            PlaybackWork::Open => self.config.open_cost,
            PlaybackWork::Seek => self.config.seek_cost,
            _ => 1,
        };
        let now = (self.clock)();
        let mut state = self.state.lock();
        let elapsed = now.saturating_duration_since(state.window_started);
        let window_nanos = self.config.window.as_nanos();
        let elapsed_nanos = elapsed.as_nanos();

        if elapsed_nanos >= window_nanos {
            let within_window = elapsed_nanos % window_nanos;
            state.window_started = now - nanos_to_duration(within_window);
            state.remaining = self.config.cap;
        }

        if cost > state.remaining {
            let within_window = elapsed_nanos % window_nanos;
            return Err(PlaybackBudgetError::Exhausted {
                retry_after: nanos_to_duration(window_nanos - within_window),
            });
        }
        state.remaining -= cost;
        Ok(())
    }
}

fn nanos_to_duration(nanos: u128) -> Duration {
    Duration::from_nanos(nanos.min(u128::from(u64::MAX)) as u64)
}

/// Proof that one whole command was admitted by `PlaybackBudget::admit`.
/// Private fields prevent callers from manufacturing authorization.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackPermit {
    admitted: bool,
    work: PlaybackWork,
}

impl PlaybackPermit {
    pub(crate) fn ensure_admitted(&self) -> Result<(), PlaybackBudgetError> {
        if self.admitted {
            Ok(())
        } else {
            Err(PlaybackBudgetError::InvalidPermit)
        }
    }

    pub(crate) fn ensure_work(&self, work: PlaybackWork) -> Result<(), PlaybackBudgetError> {
        if self.admitted && self.work == work {
            Ok(())
        } else {
            Err(PlaybackBudgetError::InvalidPermit)
        }
    }
}

#[cfg(feature = "video")]
#[derive(Clone, Copy)]
enum PlaybackAuthorization<'a> {
    Admitted(&'a PlaybackPermit),
    Metered(&'a PlaybackBudget),
}

#[cfg(feature = "video")]
fn charge_inner(
    authorization: PlaybackAuthorization<'_>,
    work: PlaybackWork,
) -> anyhow::Result<Option<Duration>> {
    let result = match authorization {
        PlaybackAuthorization::Admitted(permit) => permit.ensure_admitted(),
        PlaybackAuthorization::Metered(budget) => budget.charge(work),
    };
    match result {
        Ok(()) => Ok(None),
        Err(PlaybackBudgetError::Exhausted { retry_after }) => Ok(Some(retry_after)),
        Err(error) => Err(error.into()),
    }
}

#[derive(Clone, Copy, Debug)]
struct MediaTimeline {
    anchor_media: Duration,
    anchor_wall: Instant,
    rate: f32,
    advancing: bool,
}

impl MediaTimeline {
    fn new(now: Instant) -> Self {
        Self {
            anchor_media: Duration::ZERO,
            anchor_wall: now,
            rate: 1.0,
            advancing: false,
        }
    }

    fn rebase(&mut self, media: Duration, now: Instant, advancing: bool) {
        self.anchor_media = media;
        self.anchor_wall = now;
        self.advancing = advancing;
    }

    #[cfg(feature = "video")]
    fn rebase_audio(&mut self, reading: &AudioReading, advancing: bool) {
        self.anchor_media = reading.consumed;
        self.anchor_wall = reading.observed_at;
        self.rate = reading.rate;
        self.advancing = advancing;
    }

    fn set_rate(&mut self, rate: f32, now: Instant) {
        let media = self.position_at(now);
        self.rebase(media, now, self.advancing);
        self.rate = rate;
    }

    fn position_at(&self, now: Instant) -> Duration {
        if self.advancing {
            self.anchor_media
                + media_elapsed(now.saturating_duration_since(self.anchor_wall), self.rate)
        } else {
            self.anchor_media
        }
    }
}

#[cfg(feature = "video")]
#[derive(Clone, Copy, Debug)]
struct AudioReading {
    /// Absolute media timestamp pulled by the output, relative to the current
    /// seek generation. This is not a claim about physical speaker latency.
    consumed: Duration,
    /// Measured media time waiting in the output queue.
    queued: Duration,
    queued_sources: usize,
    finished: bool,
    generation: u64,
    rate: f32,
    observed_at: Instant,
}

pub struct VideoPlayer {
    state: PlaybackState,
    budget: std::sync::Arc<PlaybackBudget>,
    clock: Arc<PlaybackClock>,
    timeline: MediaTimeline,
    #[cfg(feature = "video")]
    audio_generation: u64,
    #[cfg(feature = "video")]
    audio_drained: bool,
    #[cfg(feature = "video")]
    budget_paused: bool,
    duration: Duration,
    #[cfg(feature = "video")]
    decoder: Option<VideoDecoderInner>,
    /// Set by the widget to abort a blocking FFmpeg open/read in the worker.
    #[cfg(feature = "video")]
    cancel: Arc<AtomicBool>,
}

impl VideoPlayer {
    pub(crate) fn with_budget(budget: Arc<PlaybackBudget>) -> Self {
        let clock = {
            let budget = Arc::clone(&budget);
            move || budget.now()
        };
        Self::with_clocks(budget, clock)
    }

    fn with_clocks(
        budget: Arc<PlaybackBudget>,
        clock: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Self {
        let now = clock();
        Self {
            state: PlaybackState::Stopped,
            budget,
            clock: Arc::new(clock),
            timeline: MediaTimeline::new(now),
            #[cfg(feature = "video")]
            audio_generation: 0,
            #[cfg(feature = "video")]
            audio_drained: false,
            #[cfg(feature = "video")]
            budget_paused: false,
            duration: Duration::ZERO,
            #[cfg(feature = "video")]
            decoder: None,
            #[cfg(feature = "video")]
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn now(&self) -> Instant {
        (self.clock)()
    }

    /// Share the worker's cancel flag with this player's FFmpeg inputs.
    #[cfg(feature = "video")]
    pub fn set_cancel_flag(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = cancel;
    }

    /// Open a local video file and decode its poster frame without playing.
    ///
    /// expect: Opening a video makes its first frame available while playback
    /// remains stopped.
    /// [P1] Motivating: the operator can inspect media before choosing Play.
    /// pre: `path` names a source with a decodable video stream.
    /// post: returns the first frame and leaves `is_playing() == false`.
    /// [P2] Constraining: opening never starts unsolicited audio.
    #[cfg(all(feature = "video", test))]
    pub fn open(&mut self, path: &Path) -> anyhow::Result<DecodedFrame> {
        let permit = self.budget.admit(PlaybackWork::Open)?;
        self.open_with_permit(path, &permit)
    }

    pub(crate) fn open_with_permit(
        &mut self,
        path: &Path,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<DecodedFrame> {
        self.open_inner(path, None, "video source", permit)
    }

    /// Open a remote stream for playback. `video_url` is the direct media
    /// URL (FFmpeg's http/https handlers stream it); `audio_url` carries the
    /// separate audio-only URL for DASH sources — `None` means the video URL
    /// already contains audio (progressive format or direct file).
    #[cfg(all(feature = "video", test))]
    pub fn open_stream(
        &mut self,
        video_url: &str,
        audio_url: Option<&str>,
    ) -> anyhow::Result<DecodedFrame> {
        let permit = self.budget.admit(PlaybackWork::Open)?;
        self.open_stream_with_permit(video_url, audio_url, &permit)
    }

    pub(crate) fn open_stream_with_permit(
        &mut self,
        video_url: &str,
        audio_url: Option<&str>,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<DecodedFrame> {
        self.open_inner(
            Path::new(video_url),
            audio_url.map(Path::new),
            "video stream",
            permit,
        )
    }

    fn open_inner(
        &mut self,
        video_path: &Path,
        audio_path: Option<&Path>,
        kind_label: &str,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<DecodedFrame> {
        permit.ensure_work(PlaybackWork::Open)?;
        #[cfg(feature = "video")]
        {
            let mut decoder = VideoDecoderInner::open(video_path, audio_path, self.cancel.clone())?;
            let first_frame =
                match decoder.decode_first_frame(PlaybackAuthorization::Admitted(permit))? {
                    DecodeOutcome::Frame(frame) => frame,
                    DecodeOutcome::Pending => {
                        return Err(anyhow::anyhow!("{kind_label} produced no initial frame"));
                    }
                    DecodeOutcome::EndOfStream => {
                        return Err(anyhow::anyhow!("{kind_label} ended before its first frame"));
                    }
                    DecodeOutcome::RetryAfter(delay) => {
                        return Err(anyhow::anyhow!(
                            "admitted open returned an unexpected retry after {delay:?}"
                        ));
                    }
                };
            let first_presentation = first_frame.presentation_time;
            decoder.anchor_audio_at(first_presentation, permit)?;
            self.duration = decoder.duration();
            self.decoder = Some(decoder);
            self.state = PlaybackState::Stopped;
            let now = self.now();
            self.timeline = MediaTimeline::new(now);
            self.timeline.rebase(first_presentation, now, false);
            #[cfg(feature = "video")]
            {
                self.audio_generation = self
                    .audio_reading_at(now)
                    .map_or(0, |reading| reading.generation);
                self.audio_drained = false;
                self.budget_paused = false;
            }
            Ok(first_frame)
        }
        #[cfg(not(feature = "video"))]
        {
            let _ = (video_path, audio_path, kind_label, permit);
            Err(anyhow::anyhow!(
                "video decode is not enabled — rebuild with \
                 --features hkask-media-widget/video (system FFmpeg) or \
                 --features hkask-media-widget/vendored (compiled FFmpeg)"
            ))
        }
    }

    /// Whether the opened source carries an audio pipeline.
    #[cfg(feature = "video")]
    #[must_use]
    fn has_audio(&self) -> bool {
        #[cfg(feature = "video")]
        {
            self.decoder
                .as_ref()
                .is_some_and(VideoDecoderInner::has_audio)
        }
        #[cfg(not(feature = "video"))]
        {
            false
        }
    }

    /// Number of audio sources queued on the output player. Test-only:
    /// asserts that pumping actually queues samples, not just that the
    /// pipeline exists.
    #[cfg(all(feature = "video", test))]
    #[must_use]
    pub fn audio_queue_len(&self) -> usize {
        #[cfg(feature = "video")]
        {
            self.decoder
                .as_ref()
                .and_then(VideoDecoderInner::audio_queue_len)
                .unwrap_or(0)
        }
        #[cfg(not(feature = "video"))]
        {
            0
        }
    }

    #[cfg(all(feature = "video", test))]
    fn append_silence_chunk_for_test(&mut self) {
        if let Some(decoder) = &mut self.decoder {
            decoder.append_silence_chunk_for_test();
        }
    }

    #[cfg(all(feature = "video", test))]
    fn drain_audio_output_for_test(&mut self) {
        if let Some(decoder) = &mut self.decoder {
            decoder.drain_audio_output_for_test();
        }
    }

    /// Total appended audio time — chunks that reached the output player,
    /// consumed or not. The drain-proof form of `audio_queue_len`: an
    /// instantaneous queue length races the output device's drain speed
    /// (a CI virtual device drains the queue between ticks; a real device
    /// drains at 1x), while the appended total only grows.
    #[cfg(all(feature = "video", test))]
    #[must_use]
    pub fn audio_appended(&self) -> Duration {
        #[cfg(feature = "video")]
        {
            self.decoder
                .as_ref()
                .and_then(VideoDecoderInner::audio_appended)
                .unwrap_or(Duration::ZERO)
        }
        #[cfg(not(feature = "video"))]
        {
            Duration::ZERO
        }
    }

    #[cfg(all(feature = "video", test))]
    fn set_virtual_audio_consumed(&mut self, consumed: Duration) {
        #[cfg(feature = "video")]
        if let Some(decoder) = &mut self.decoder {
            decoder.set_virtual_audio_consumed(consumed);
        }
        #[cfg(not(feature = "video"))]
        let _ = consumed;
    }

    #[cfg(all(feature = "video", test))]
    fn set_real_output_position_for_test(&self, position: Duration) -> anyhow::Result<()> {
        #[cfg(feature = "video")]
        if let Some(decoder) = &self.decoder {
            return decoder.set_real_output_position(position);
        }
        #[cfg(not(feature = "video"))]
        let _ = position;
        Ok(())
    }

    #[cfg(all(feature = "video", test))]
    fn first_retained_audio_source_ms(&self) -> Option<Duration> {
        #[cfg(feature = "video")]
        {
            return self.decoder.as_ref()?.first_retained_audio_source_ms();
        }
        #[cfg(not(feature = "video"))]
        None
    }

    #[cfg(all(feature = "video", test))]
    fn first_retained_audio_media_ms(&self) -> Option<Duration> {
        #[cfg(feature = "video")]
        {
            return self.decoder.as_ref()?.first_retained_audio_media_ms();
        }
        #[cfg(not(feature = "video"))]
        None
    }

    #[cfg(all(feature = "video", test))]
    pub fn play(&mut self) {
        let work = if self.state == PlaybackState::Finished {
            PlaybackWork::Seek
        } else {
            PlaybackWork::Command
        };
        let permit = self.budget.admit(work).expect("test play admission");
        self.play_with_permit(&permit).expect("test play");
    }

    /// Start playback and rebase the one timeline before audio resumes.
    pub(crate) fn play_with_permit(&mut self, permit: &PlaybackPermit) -> anyhow::Result<()> {
        let restart_permit;
        let permit =
            if self.state == PlaybackState::Finished && permit.work == PlaybackWork::Command {
                restart_permit = self.budget.admit(PlaybackWork::Seek)?;
                &restart_permit
            } else {
                permit
            };
        let work = if self.state == PlaybackState::Finished {
            PlaybackWork::Seek
        } else {
            PlaybackWork::Command
        };
        permit.ensure_work(work)?;
        #[cfg(feature = "video")]
        if self.state == PlaybackState::Playing && self.budget_paused {
            return Ok(());
        }
        let now = self.now();
        if self.state == PlaybackState::Finished {
            self.timeline.rebase(Duration::ZERO, now, false);
            #[cfg(feature = "video")]
            {
                self.audio_drained = false;
                self.budget_paused = false;
                if let Some(decoder) = &mut self.decoder {
                    decoder.reset_after_seek(Duration::ZERO, permit)?;
                }
            }
        }
        let media = self.timeline.position_at(now);
        self.timeline.rebase(media, now, true);
        self.state = PlaybackState::Playing;
        #[cfg(feature = "video")]
        {
            self.budget_paused = false;
            if let Some(decoder) = &mut self.decoder {
                decoder.resume_audio();
            }
            self.sync_timeline_at(now);
        }
        Ok(())
    }

    /// Freeze the timeline at its sampled timestamp and pause output. Physical
    /// device delay is not measured by this cursor.
    fn pause_inner(&mut self) {
        if self.state == PlaybackState::Playing {
            let now = self.now();
            #[cfg(feature = "video")]
            self.sync_timeline_at(now);
            let media = self.timeline.position_at(now);
            self.timeline.rebase(media, now, false);
            self.state = PlaybackState::Paused;
            #[cfg(feature = "video")]
            {
                self.budget_paused = false;
                if let Some(decoder) = &mut self.decoder {
                    decoder.pause_audio();
                }
            }
        }
    }

    #[cfg(all(feature = "video", test))]
    pub fn pause(&mut self) {
        let permit = self
            .budget
            .admit(PlaybackWork::Command)
            .expect("test pause");
        self.pause_with_permit(&permit).expect("test pause");
    }

    pub(crate) fn pause_with_permit(&mut self, permit: &PlaybackPermit) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Command)?;
        self.pause_inner();
        Ok(())
    }

    pub(crate) fn pause_lifecycle(&mut self) {
        self.pause_inner();
    }

    /// Stop playback and reset the shared stream/running-time origin.
    pub(crate) fn stop_with_permit(&mut self, permit: &PlaybackPermit) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Seek)?;
        let now = self.now();
        self.state = PlaybackState::Stopped;
        self.timeline.rebase(Duration::ZERO, now, false);
        #[cfg(feature = "video")]
        {
            self.audio_drained = false;
            self.budget_paused = false;
            if let Some(decoder) = &mut self.decoder {
                decoder.reset_after_seek(Duration::ZERO, permit)?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn set_speed(&mut self, rate: f32) -> anyhow::Result<()> {
        let permit = self.budget.admit(PlaybackWork::Command)?;
        self.set_speed_with_permit(rate, &permit)
    }

    /// Rebase at the old rate before applying the new one.
    pub(crate) fn set_speed_with_permit(
        &mut self,
        rate: f32,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Command)?;
        if !rate.is_finite() || rate <= 0.0 {
            return Err(anyhow::anyhow!("playback rate must be finite and positive"));
        }
        let now = self.now();
        #[cfg(feature = "video")]
        if self.state == PlaybackState::Playing {
            self.sync_timeline_at(now);
        }
        let media = self.timeline.position_at(now);
        let advancing = self.timeline.advancing;
        self.timeline.rebase(media, now, false);
        #[cfg(feature = "video")]
        let apply_rate = if let Some(decoder) = &mut self.decoder {
            match decoder.set_speed(rate, permit) {
                Ok(change) => change == RateChange::Applied,
                Err(error) => {
                    self.timeline.rebase(media, now, advancing);
                    return Err(error);
                }
            }
        } else {
            true
        };
        #[cfg(not(feature = "video"))]
        let apply_rate = true;
        self.timeline.rebase(media, now, advancing);
        if apply_rate {
            self.timeline.set_rate(rate, now);
        }
        Ok(())
    }

    #[cfg(all(feature = "video", test))]
    pub fn seek(&mut self, position: Duration) {
        let permit = self.budget.admit(PlaybackWork::Seek).expect("test seek");
        self.seek_with_permit(position, &permit).expect("test seek");
    }

    /// Seek both streams to one absolute media timestamp. A seek during
    /// budget backoff keeps output paused until a complete tick succeeds.
    pub(crate) fn seek_with_permit(
        &mut self,
        position: Duration,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<()> {
        permit.ensure_work(PlaybackWork::Seek)?;
        let now = self.now();
        if self.state == PlaybackState::Finished {
            self.state = PlaybackState::Paused;
        }
        #[cfg(feature = "video")]
        let output_running = false;
        #[cfg(not(feature = "video"))]
        let output_running = self.state == PlaybackState::Playing;
        self.timeline.rebase(position, now, output_running);
        #[cfg(feature = "video")]
        {
            self.audio_drained = false;
            if let Some(decoder) = &mut self.decoder {
                decoder.reset_after_seek(position, permit)?;
            }
            if let Some(reading) = self.audio_reading_at(now) {
                self.audio_generation = reading.generation;
            }
        }
        Ok(())
    }

    /// Test seam for whole-command admission before paused seek decoding.
    #[cfg(all(feature = "video", test))]
    fn seek_and_decode(&mut self, position: Duration) -> anyhow::Result<Option<DecodedFrame>> {
        let permit = self.budget.admit(PlaybackWork::Seek)?;
        self.seek_and_decode_with_permit(position, &permit)
    }

    fn seek_and_decode_with_permit(
        &mut self,
        position: Duration,
        permit: &PlaybackPermit,
    ) -> anyhow::Result<Option<DecodedFrame>> {
        self.seek_with_permit(position, permit)?;
        #[cfg(feature = "video")]
        {
            if let Some(decoder) = &mut self.decoder {
                return match decoder
                    .decode_frame_at(position, PlaybackAuthorization::Admitted(permit))?
                {
                    DecodeOutcome::Frame(frame) => Ok(Some(frame)),
                    DecodeOutcome::Pending | DecodeOutcome::EndOfStream => Ok(None),
                    DecodeOutcome::RetryAfter(delay) => Err(anyhow::anyhow!(
                        "admitted seek returned an unexpected retry after {delay:?}"
                    )),
                };
            }
        }
        Ok(None)
    }

    #[cfg(feature = "video")]
    fn audio_reading_at(&self, now: Instant) -> Option<AudioReading> {
        self.decoder
            .as_ref()
            .and_then(|decoder| decoder.audio_reading(now))
    }

    #[cfg(all(feature = "video", test))]
    fn audio_reading(&self) -> Option<AudioReading> {
        self.audio_reading_at(self.now())
    }

    /// Re-anchor the one timeline from one timestamped output observation. FFmpeg
    /// ffplay and Chromium use media-anchor + elapsed-running-time × rate;
    /// GStreamer's distinction keeps seek/stream time separate from running
    /// time. Research run 59404b9896f029c1.
    #[cfg(feature = "video")]
    fn sync_timeline_at(&mut self, now: Instant) {
        let Some(reading) = self.audio_reading_at(now) else {
            let media = self.timeline.position_at(now);
            let advancing =
                !self.has_audio() && self.state == PlaybackState::Playing && !self.budget_paused;
            self.timeline.rebase(media, now, advancing);
            return;
        };
        if reading.generation != self.audio_generation {
            self.audio_generation = reading.generation;
            self.audio_drained = false;
        }
        if self.budget_paused {
            self.timeline.rebase_audio(&reading, false);
            return;
        }

        let was_advancing = self.timeline.advancing;
        if reading.finished {
            if self.audio_drained {
                // The tail has one wall-running anchor, not a second audio
                // candidate. Re-basing at the current value is continuous.
                let media = self.timeline.position_at(now);
                self.timeline.rebase(media, now, true);
            } else {
                self.audio_drained = true;
                self.timeline.rebase_audio(&reading, true);
            }
            return;
        }

        self.audio_drained = false;
        let advancing = reading.queued_sources > 0 || !reading.queued.is_zero();
        self.timeline.rebase_audio(&reading, advancing);
        if advancing && !was_advancing {
            if let Some(decoder) = &mut self.decoder {
                decoder.resume_audio();
            }
        }
    }

    /// Freeze output and media time on the first exhausted operation. Later
    /// retries keep both paused; backoff never accumulates catch-up debt.
    #[cfg(feature = "video")]
    fn pause_for_budget(&mut self) {
        if self.state != PlaybackState::Playing || self.budget_paused {
            return;
        }
        let now = self.now();
        if let Some(reading) = self.audio_reading_at(now) {
            self.audio_generation = reading.generation;
            self.timeline.rebase_audio(&reading, false);
        } else {
            let media = self.timeline.position_at(now);
            self.timeline.rebase(media, now, false);
        }
        self.budget_paused = true;
        if let Some(decoder) = &mut self.decoder {
            decoder.pause_audio();
        }
    }

    /// Resume only after a complete successful tick, then take a fresh output
    /// sample so retry time cannot appear as independent media drift.
    #[cfg(feature = "video")]
    pub(crate) fn resume_after_budget(&mut self) {
        if !self.budget_paused {
            return;
        }
        let now = self.now();
        self.budget_paused = false;
        self.sync_timeline_at(now);
        if self.timeline.advancing {
            if let Some(decoder) = &mut self.decoder {
                decoder.resume_audio();
            }
        }
    }

    /// Evaluate the single anchored media timeline at the injected clock.
    #[must_use]
    pub fn position(&self) -> Duration {
        self.timeline.position_at(self.now())
    }

    /// Position for presentation surfaces. Decode keeps the raw clock; user-
    /// facing snapshots, transport labels, and trim marks stop at the known
    /// media duration. Unknown duration (zero) is unbounded.
    #[must_use]
    pub fn presentation_position(&self) -> Duration {
        let position = self.position();
        if self.duration > Duration::ZERO {
            position.min(self.duration)
        } else {
            position
        }
    }

    /// Get the total duration.
    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// Get the playback state.
    #[must_use]
    pub fn state(&self) -> PlaybackState {
        self.state
    }

    /// Whether playback is active.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    /// Queue audio and decode video against the same anchored media position.
    /// Exhaustion freezes both outputs until one complete tick succeeds.
    pub fn advance_and_decode(&mut self) -> anyhow::Result<PlaybackAdvance> {
        if self.state != PlaybackState::Playing {
            return Ok(PlaybackAdvance::Decoded(None));
        }
        // No umbrella tick charge: it double-counts nested work and can starve
        // a one-unit window before any inner operation runs. Blocking poll
        // waits are idle; actual work is charged at the operation boundaries.
        #[cfg(feature = "video")]
        {
            let now = self.now();
            if let Some(decoder) = &mut self.decoder {
                decoder.apply_pending_speed_if_drained()?;
            }
            if !self.budget_paused {
                self.sync_timeline_at(now);
            }
            let position = self.timeline.position_at(now);
            let pump_retry = if let Some(decoder) = &mut self.decoder {
                decoder.pump_audio_until(
                    position + AUDIO_LEAD,
                    PlaybackAuthorization::Metered(self.budget.as_ref()),
                )?
            } else {
                None
            };
            if let Some(delay) = pump_retry {
                self.pause_for_budget();
                return Ok(PlaybackAdvance::RetryAfter(delay));
            }

            // A refill can end starvation before the video target is chosen.
            if !self.budget_paused {
                self.sync_timeline_at(now);
            }
            let position = self.timeline.position_at(now);
            let outcome = if let Some(decoder) = &mut self.decoder {
                if decoder.video_finished() {
                    DecodeOutcome::EndOfStream
                } else {
                    decoder.decode_frame_at(
                        position,
                        PlaybackAuthorization::Metered(self.budget.as_ref()),
                    )?
                }
            } else {
                DecodeOutcome::Pending
            };
            let presentation_finished = matches!(outcome, DecodeOutcome::EndOfStream)
                && self
                    .decoder
                    .as_ref()
                    .is_some_and(VideoDecoderInner::presentation_finished);
            if presentation_finished {
                let finished_at = if self.duration > Duration::ZERO {
                    self.duration
                } else {
                    position
                };
                self.timeline.rebase(finished_at, now, false);
                self.state = PlaybackState::Finished;
                self.budget_paused = false;
                if let Some(decoder) = &mut self.decoder {
                    decoder.pause_audio();
                }
                return Ok(PlaybackAdvance::Decoded(None));
            }

            let frame = match outcome {
                DecodeOutcome::Frame(frame) => Some(frame),
                DecodeOutcome::Pending | DecodeOutcome::EndOfStream => None,
                DecodeOutcome::RetryAfter(delay) => {
                    self.pause_for_budget();
                    return Ok(PlaybackAdvance::RetryAfter(delay));
                }
            };
            self.resume_after_budget();
            return Ok(PlaybackAdvance::Decoded(frame));
        }

        #[cfg(not(feature = "video"))]
        {
            let now = self.now();
            let media = self.timeline.position_at(now);
            self.timeline.rebase(media, now, true);
            Ok(PlaybackAdvance::Decoded(None))
        }
    }
}

/// Non-blocking widget adapter. A dedicated thread owns the FFmpeg/rodio
/// engine; GPUI sends controls and drains already-produced updates.
pub(crate) struct WidgetVideoPlayer {
    budget: Arc<PlaybackBudget>,
    commands: std::sync::mpsc::Sender<VideoWorkerCommand>,
    pending_commands: std::collections::VecDeque<VideoCommand>,
    retry_after: Option<Duration>,
    foreground_retry: Option<Duration>,
    freeze_sent: bool,
    events: std::sync::mpsc::Receiver<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    state: PlaybackState,
    position: Duration,
    duration: Duration,
    pending_error: Option<String>,
    pending_event: Option<VideoWorkerEvent>,
    pending_transport_acks: usize,
    generation: u64,
    last_transport_sequence: u64,
    last_frame_sequence: u64,
    worker_disconnected_reported: bool,
    /// Set before a command that must interrupt a blocking FFmpeg open/read
    /// in the worker; the worker clears it when it handles the command.
    cancel: Arc<AtomicBool>,
}

pub(crate) struct WidgetVideoPoll {
    pub frame: Option<DecodedFrame>,
    pub events: Vec<VideoPlaybackEvent>,
    pub retry_after: Option<Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VideoPlaybackEvent {
    Opened,
    Seeked,
    Completed,
    Failed(String),
}

#[cfg(test)]
impl WidgetVideoPoll {
    fn has_opened(&self) -> bool {
        self.events.contains(&VideoPlaybackEvent::Opened)
    }

    #[cfg(feature = "video")]
    fn has_completed(&self) -> bool {
        self.events.contains(&VideoPlaybackEvent::Completed)
    }

    fn error(&self) -> Option<&str> {
        self.events.iter().find_map(|event| match event {
            VideoPlaybackEvent::Failed(error) => Some(error.as_str()),
            VideoPlaybackEvent::Opened
            | VideoPlaybackEvent::Seeked
            | VideoPlaybackEvent::Completed => None,
        })
    }
}

const COMMAND_QUEUE_LIMIT: usize = 16;

enum VideoCommand {
    OpenLocal {
        path: std::path::PathBuf,
        generation: u64,
    },
    OpenStream {
        video_url: String,
        audio_url: Option<String>,
        generation: u64,
    },
    Play,
    Restart,
    Pause,
    Stop {
        generation: u64,
    },
    Seek {
        position: Duration,
        generation: u64,
    },
    SetSpeed {
        rate: f32,
    },
}

impl VideoCommand {
    fn work(&self) -> PlaybackWork {
        match self {
            Self::OpenLocal { .. } | Self::OpenStream { .. } => PlaybackWork::Open,
            Self::Seek { .. } | Self::Stop { .. } | Self::Restart => PlaybackWork::Seek,
            _ => PlaybackWork::Command,
        }
    }
}

struct AdmittedVideoCommand {
    command: VideoCommand,
    permit: PlaybackPermit,
}

/// Paid playback work is distinct from lifecycle messages, which must remain
/// able to stop output during exhaustion or teardown.
enum VideoWorkerCommand {
    Work(AdmittedVideoCommand),
    BudgetSuspend,
    Suspend { generation: u64 },
    Shutdown,
}

enum VideoWorkerEvent {
    Opened {
        generation: u64,
        sequence: u64,
        snapshot: VideoSnapshot,
    },
    Seeked {
        generation: u64,
        sequence: u64,
        snapshot: VideoSnapshot,
    },
    TransportState {
        generation: u64,
        sequence: u64,
        snapshot: VideoSnapshot,
    },
    Completed {
        generation: u64,
        sequence: u64,
        snapshot: VideoSnapshot,
    },
    Failed {
        generation: u64,
        sequence: u64,
        error: String,
    },
}

#[cfg(test)]
impl VideoWorkerEvent {
    #[cfg(feature = "video")]
    fn sequence(&self) -> u64 {
        match self {
            Self::Opened { sequence, .. }
            | Self::Seeked { sequence, .. }
            | Self::TransportState { sequence, .. }
            | Self::Completed { sequence, .. }
            | Self::Failed { sequence, .. } => *sequence,
        }
    }
}

#[derive(Clone, Copy)]
struct VideoSnapshot {
    state: PlaybackState,
    position: Duration,
    duration: Duration,
}

struct PendingPublication {
    frame: Option<DecodedFrame>,
    snapshot: VideoSnapshot,
}

impl VideoSnapshot {
    fn from_player(player: &VideoPlayer) -> Self {
        Self {
            state: player.state(),
            position: player.presentation_position(),
            duration: player.duration(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoDeliveryStats {
    pub published_frames: u64,
    pub replaced_frames: u64,
    pub consumed_frames: u64,
    pub pending_frames: usize,
    pub max_pending_frames: usize,
    pub last_consumed_pts_ms: Option<u64>,
    pub out_of_order_frames: u64,
}

#[derive(Clone, Default)]
struct LatestFrameMailbox {
    state: std::sync::Arc<parking_lot::Mutex<LatestFrameState>>,
}

#[derive(Default)]
struct LatestFrameState {
    frame: Option<DecodedFrame>,
    snapshot: Option<VideoSnapshot>,
    generation: u64,
    sequence: u64,
    stats: VideoDeliveryStats,
    delivery_backpressure: bool,
}

struct LatestFrameUpdate {
    frame: Option<DecodedFrame>,
    snapshot: VideoSnapshot,
    generation: u64,
    sequence: u64,
}

impl LatestFrameMailbox {
    /// expect: Publishing frames faster than the foreground consumes them keeps
    /// only the newest full frame while preserving the latest playback state.
    /// [P9] Motivating: delayed GPUI work cannot create unbounded frame memory.
    /// pre: `sequence` is monotonically increasing for one worker.
    /// post: pending frame count is at most one; a newer frame replaces an older one.
    /// [P1] Constraining: replacement never duplicates a frame.
    fn publish(
        &self,
        frame: Option<DecodedFrame>,
        snapshot: VideoSnapshot,
        generation: u64,
        sequence: u64,
    ) {
        let mut state = self.state.lock();
        if generation != state.generation {
            return;
        }
        state.snapshot = Some(snapshot);
        state.sequence = sequence;
        if let Some(frame) = frame {
            state.stats.published_frames = state.stats.published_frames.saturating_add(1);
            if state.frame.replace(frame).is_some() {
                state.stats.replaced_frames = state.stats.replaced_frames.saturating_add(1);
            }
            state.stats.pending_frames = 1;
            state.stats.max_pending_frames = state.stats.max_pending_frames.max(1);
        }
    }

    fn has_update(&self) -> bool {
        self.state.lock().snapshot.is_some()
    }

    fn set_delivery_backpressure(&self, enabled: bool) {
        self.state.lock().delivery_backpressure = enabled;
    }

    fn waits_for_consumer(&self) -> bool {
        let state = self.state.lock();
        state.delivery_backpressure && state.frame.is_some()
    }

    fn take(&self) -> Option<LatestFrameUpdate> {
        let mut state = self.state.lock();
        let snapshot = state.snapshot.take()?;
        let frame = state.frame.take();
        if frame.is_some() {
            state.stats.pending_frames = 0;
        }
        Some(LatestFrameUpdate {
            frame,
            snapshot,
            generation: state.generation,
            sequence: state.sequence,
        })
    }

    fn record_consumed(&self, frame: &DecodedFrame) {
        let mut state = self.state.lock();
        let pts_ms = frame.presentation_time.as_millis() as u64;
        if state
            .stats
            .last_consumed_pts_ms
            .is_some_and(|last_pts_ms| pts_ms <= last_pts_ms)
        {
            state.stats.out_of_order_frames = state.stats.out_of_order_frames.saturating_add(1);
        }
        state.stats.last_consumed_pts_ms = Some(pts_ms);
        state.stats.consumed_frames = state.stats.consumed_frames.saturating_add(1);
    }

    fn invalidate(&self, generation: u64) {
        let mut state = self.state.lock();
        state.frame = None;
        state.snapshot = None;
        state.generation = generation;
        state.stats.pending_frames = 0;
    }

    #[cfg(any(test, feature = "bench-support"))]
    fn stats(&self) -> VideoDeliveryStats {
        self.state.lock().stats
    }
}

impl WidgetVideoPlayer {
    #[cfg(test)]
    pub fn new() -> anyhow::Result<Self> {
        Self::with_budget(Arc::new(PlaybackBudget::default()))
    }

    pub(crate) fn with_budget(budget: Arc<PlaybackBudget>) -> anyhow::Result<Self> {
        let (command_tx, command_rx) = std::sync::mpsc::channel();
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let worker_frames = frames.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_budget = Arc::clone(&budget);
        std::thread::Builder::new()
            .name("hkask-video-playback".to_string())
            .spawn(move || {
                run_video_worker(
                    command_rx,
                    event_tx,
                    worker_frames,
                    worker_cancel,
                    worker_budget,
                )
            })
            .map_err(|error| anyhow::anyhow!("failed to start video playback worker: {error}"))?;
        Ok(Self {
            budget,
            commands: command_tx,
            pending_commands: std::collections::VecDeque::new(),
            retry_after: None,
            foreground_retry: None,
            freeze_sent: false,
            events: event_rx,
            frames,
            state: PlaybackState::Stopped,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            pending_error: None,
            pending_event: None,
            generation: 0,
            last_transport_sequence: 0,
            last_frame_sequence: 0,
            pending_transport_acks: 0,
            worker_disconnected_reported: false,
            cancel,
        })
    }

    pub fn open(&mut self, path: &Path) -> bool {
        let Some(generation) = self.begin_generation_checked() else {
            return false;
        };
        self.reset_for_open();
        self.send(VideoCommand::OpenLocal {
            path: path.to_path_buf(),
            generation,
        })
    }

    pub fn open_stream(&mut self, video_url: &str, audio_url: Option<&str>) -> bool {
        let Some(generation) = self.begin_generation_checked() else {
            return false;
        };
        self.reset_for_open();
        self.send(VideoCommand::OpenStream {
            video_url: video_url.to_string(),
            audio_url: audio_url.map(str::to_string),
            generation,
        })
    }

    pub fn play(&mut self) -> bool {
        let command = if self.state == PlaybackState::Finished {
            VideoCommand::Restart
        } else {
            VideoCommand::Play
        };
        let accepted = self.send(command);
        if accepted {
            self.state = PlaybackState::Playing;
            self.pending_transport_acks = self.pending_transport_acks.saturating_add(1);
        }
        accepted
    }

    pub fn pause(&mut self) -> bool {
        let accepted = self.send(VideoCommand::Pause);
        if accepted {
            self.state = PlaybackState::Paused;
            self.pending_transport_acks = self.pending_transport_acks.saturating_add(1);
        }
        accepted
    }

    pub fn stop(&mut self) {
        let Some(generation) = self.begin_generation_checked() else {
            return;
        };
        self.state = PlaybackState::Stopped;
        self.position = Duration::ZERO;
        self.send(VideoCommand::Stop { generation });
    }

    pub fn seek(&mut self, position: Duration) {
        let Some(generation) = self.begin_generation_checked() else {
            return;
        };
        self.position = position;
        if self.state == PlaybackState::Finished {
            self.state = PlaybackState::Paused;
        }
        self.send(VideoCommand::Seek {
            position,
            generation,
        });
    }

    /// Set the playback rate on the live player. No generation guard: the
    /// command applies to the worker's current player in channel order, and
    /// the widget resets its own rate to 1× on every load, which is the only
    /// path that replaces the worker player.
    pub fn set_speed(&mut self, rate: f32) -> bool {
        self.send(VideoCommand::SetSpeed { rate })
    }

    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    #[must_use]
    pub fn position(&self) -> Duration {
        self.position
    }

    #[must_use]
    pub fn presentation_position(&self) -> Duration {
        let position = self.position();
        if self.duration > Duration::ZERO {
            position.min(self.duration)
        } else {
            position
        }
    }

    #[must_use]
    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn poll(&mut self) -> WidgetVideoPoll {
        self.foreground_retry = None;
        let mut poll = WidgetVideoPoll {
            frame: None,
            events: Vec::new(),
            retry_after: None,
        };
        if self.worker_disconnected_reported && self.pending_error.is_none() {
            return poll;
        }
        self.flush_commands();
        if !self.worker_disconnected_reported
            && let Some(retry_after) = self.retry_after.take()
        {
            poll.retry_after = Some(retry_after);
            return poll;
        }

        if self.pending_error.is_some() {
            if !self.charge_foreground(PlaybackWork::ForegroundEvent, &mut poll) {
                return poll;
            }
            if let Some(error) = self.pending_error.take() {
                poll.events.push(VideoPlaybackEvent::Failed(error));
                if self.worker_disconnected_reported {
                    return poll;
                }
            }
        }

        if self.frames.has_update() {
            if !self.charge_foreground(PlaybackWork::ForegroundFrame, &mut poll) {
                return poll;
            }
            if let Some(update) = self.frames.take()
                && update.generation == self.generation
                && update.sequence >= self.last_frame_sequence
            {
                self.last_frame_sequence = update.sequence;
                if update.sequence > self.last_transport_sequence {
                    self.last_transport_sequence = update.sequence;
                    self.apply_snapshot(update.snapshot);
                }
                if let Some(frame) = update.frame {
                    self.frames.record_consumed(&frame);
                    poll.frame = Some(frame);
                }
            }
        }

        loop {
            let event = match self.pending_event.take() {
                Some(event) => event,
                None => match self.events.try_recv() {
                    Ok(event) => event,
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if self.worker_disconnected_reported {
                            break;
                        }
                        if !self.charge_foreground(PlaybackWork::ForegroundEvent, &mut poll) {
                            return poll;
                        }
                        self.worker_disconnected_reported = true;
                        self.state = PlaybackState::Stopped;
                        self.pending_transport_acks = 0;
                        poll.events.push(VideoPlaybackEvent::Failed(
                            "video playback worker stopped unexpectedly".to_string(),
                        ));
                        break;
                    }
                },
            };
            if !self.charge_foreground(PlaybackWork::ForegroundEvent, &mut poll) {
                self.pending_event = Some(event);
                return poll;
            }
            match event {
                VideoWorkerEvent::Opened {
                    generation,
                    sequence,
                    snapshot,
                } => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Opened);
                        if sequence > self.last_transport_sequence {
                            self.last_transport_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                VideoWorkerEvent::Seeked {
                    generation,
                    sequence,
                    snapshot,
                } => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Seeked);
                        if sequence > self.last_transport_sequence {
                            self.last_transport_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                VideoWorkerEvent::TransportState {
                    generation,
                    sequence,
                    snapshot,
                } => {
                    if generation == self.generation {
                        self.pending_transport_acks = self.pending_transport_acks.saturating_sub(1);
                        if sequence > self.last_transport_sequence {
                            self.last_transport_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                VideoWorkerEvent::Completed {
                    generation,
                    sequence,
                    snapshot,
                } => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Completed);
                        if sequence > self.last_transport_sequence {
                            self.last_transport_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                VideoWorkerEvent::Failed {
                    generation,
                    sequence,
                    error,
                } => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Failed(error));
                        if sequence > self.last_transport_sequence {
                            self.last_transport_sequence = sequence;
                            self.state = PlaybackState::Stopped;
                        }
                    }
                }
            }
        }
        poll
    }

    fn charge_foreground(&mut self, work: PlaybackWork, poll: &mut WidgetVideoPoll) -> bool {
        match self.budget.charge(work) {
            Ok(()) => {
                self.foreground_retry = None;
                true
            }
            Err(PlaybackBudgetError::Exhausted { retry_after }) => {
                self.foreground_retry = Some(retry_after);
                poll.retry_after = Some(retry_after);
                false
            }
            Err(error) => {
                self.foreground_retry = None;
                self.state = PlaybackState::Stopped;
                poll.events
                    .push(VideoPlaybackEvent::Failed(error.to_string()));
                false
            }
        }
    }

    pub(crate) fn set_delivery_backpressure(&self, enabled: bool) {
        self.frames.set_delivery_backpressure(enabled);
    }

    #[cfg(any(test, feature = "bench-support"))]
    #[must_use]
    pub fn delivery_stats(&self) -> VideoDeliveryStats {
        self.frames.stats()
    }

    #[cfg(feature = "bench-support")]
    #[must_use]
    pub fn playback_state(&self) -> PlaybackState {
        self.state
    }

    fn begin_generation(&mut self) -> u64 {
        self.generation = self.generation.saturating_add(1);
        self.pending_event = None;
        self.pending_transport_acks = 0;
        self.foreground_retry = None;
        self.frames.invalidate(self.generation);
        self.generation
    }

    fn begin_generation_checked(&mut self) -> Option<u64> {
        if self.pending_commands.len() >= COMMAND_QUEUE_LIMIT {
            self.pending_error = Some(format!("video command queue full ({COMMAND_QUEUE_LIMIT})"));
            return None;
        }
        Some(self.begin_generation())
    }

    fn reset_for_open(&mut self) {
        self.state = PlaybackState::Stopped;
        self.position = Duration::ZERO;
        self.duration = Duration::ZERO;
        self.pending_error = None;
    }

    fn apply_snapshot(&mut self, snapshot: VideoSnapshot) {
        self.state = snapshot.state;
        self.position = snapshot.position;
        self.duration = snapshot.duration;
    }

    fn send(&mut self, command: VideoCommand) -> bool {
        if self.pending_commands.len() >= COMMAND_QUEUE_LIMIT {
            self.pending_error = Some(format!("video command queue full ({COMMAND_QUEUE_LIMIT})"));
            return false;
        }
        self.pending_commands.push_back(command);
        self.flush_commands()
    }

    /// Admit retained commands in FIFO order before they reach the worker.
    /// Exhaustion leaves the command queued and pauses output without changing
    /// the operator's requested state.
    fn flush_commands(&mut self) -> bool {
        self.retry_after = None;
        while let Some(work) = self.pending_commands.front().map(VideoCommand::work) {
            match self.budget.admit(work) {
                Ok(permit) => {
                    let Some(command) = self.pending_commands.pop_front() else {
                        return true;
                    };
                    if matches!(
                        &command,
                        VideoCommand::OpenLocal { .. }
                            | VideoCommand::OpenStream { .. }
                            | VideoCommand::Pause
                            | VideoCommand::Stop { .. }
                            | VideoCommand::Seek { .. }
                    ) {
                        self.cancel.store(true, Ordering::Relaxed);
                    }
                    let admitted = AdmittedVideoCommand { command, permit };
                    if self
                        .commands
                        .send(VideoWorkerCommand::Work(admitted))
                        .is_err()
                    {
                        self.mark_worker_disconnected();
                        return false;
                    }
                    self.freeze_sent = false;
                }
                Err(PlaybackBudgetError::Exhausted { retry_after }) => {
                    self.retry_after = Some(retry_after);
                    return self.freeze_output();
                }
                Err(error) => {
                    self.state = PlaybackState::Stopped;
                    self.pending_error = Some(error.to_string());
                    self.pending_commands.clear();
                    return false;
                }
            }
        }
        true
    }

    fn freeze_output(&mut self) -> bool {
        if self.worker_disconnected_reported {
            self.mark_worker_disconnected();
            return false;
        }
        if self.freeze_sent {
            return true;
        }
        self.freeze_sent = true;
        if self
            .commands
            .send(VideoWorkerCommand::BudgetSuspend)
            .is_err()
        {
            self.mark_worker_disconnected();
            return false;
        }
        true
    }

    fn mark_worker_disconnected(&mut self) {
        self.state = PlaybackState::Stopped;
        self.worker_disconnected_reported = true;
        self.pending_error = Some("video playback worker stopped unexpectedly".to_string());
        self.pending_commands.clear();
        self.pending_event = None;
        self.pending_transport_acks = 0;
        self.frames.invalidate(self.generation);
        self.retry_after = None;
        self.foreground_retry = None;
    }

    pub(crate) fn suspend(&mut self) {
        self.frames.set_delivery_backpressure(false);
        let generation = self.begin_generation();
        self.pending_commands.clear();
        self.retry_after = None;
        self.foreground_retry = None;
        self.state = PlaybackState::Paused;
        self.freeze_sent = true;
        self.cancel.store(true, Ordering::Relaxed);
        if self
            .commands
            .send(VideoWorkerCommand::Suspend { generation })
            .is_err()
        {
            self.state = PlaybackState::Stopped;
            self.worker_disconnected_reported = true;
            self.pending_error = Some("video playback worker stopped unexpectedly".to_string());
        }
    }

    #[must_use]
    pub(crate) fn has_pending_commands(&mut self) -> bool {
        if self.worker_disconnected_reported && self.pending_error.is_none() {
            return false;
        }
        if self.pending_event.is_none() {
            match self.events.try_recv() {
                Ok(event) => self.pending_event = Some(event),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected)
                    if !self.worker_disconnected_reported =>
                {
                    return true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        !self.pending_commands.is_empty()
            || self.pending_transport_acks > 0
            || self.retry_after.is_some()
            || self.foreground_retry.is_some()
            || self.pending_event.is_some()
            || self.pending_error.is_some()
            || self.frames.has_update()
    }
}

impl Drop for WidgetVideoPlayer {
    fn drop(&mut self) {
        self.frames.set_delivery_backpressure(false);
        self.cancel.store(true, Ordering::Relaxed);
        if self.commands.send(VideoWorkerCommand::Shutdown).is_err() {
            log::debug!("hkask-media-widget: video worker already stopped");
        }
    }
}

/// Publish one open attempt's outcome to the frame mailbox and event channel.
/// Returns false when the event channel is closed, telling the worker to stop.
fn publish_open_result(
    result: anyhow::Result<DecodedFrame>,
    player: &VideoPlayer,
    frames: &LatestFrameMailbox,
    events: &std::sync::mpsc::Sender<VideoWorkerEvent>,
    generation: u64,
    sequence: &mut u64,
) -> bool {
    *sequence = sequence.saturating_add(1);
    match result {
        Ok(frame) => {
            let snapshot = VideoSnapshot::from_player(player);
            frames.publish(Some(frame), snapshot, generation, *sequence);
            events
                .send(VideoWorkerEvent::Opened {
                    generation,
                    sequence: *sequence,
                    snapshot,
                })
                .is_ok()
        }
        Err(error) => events
            .send(VideoWorkerEvent::Failed {
                generation,
                sequence: *sequence,
                error: error.to_string(),
            })
            .is_ok(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerControl {
    Continue,
    Shutdown,
}

struct VideoWorker {
    budget: Arc<PlaybackBudget>,
    player: VideoPlayer,
    events: std::sync::mpsc::Sender<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    cancel: Arc<AtomicBool>,
    generation: u64,
    completed_generation: Option<u64>,
    sequence: u64,
    pending_commands: std::collections::VecDeque<AdmittedVideoCommand>,
    pending_publications: std::collections::VecDeque<PendingPublication>,
    tick_retry_at: Option<Instant>,
}

impl VideoWorker {
    fn new(
        budget: Arc<PlaybackBudget>,
        frames: LatestFrameMailbox,
        events: std::sync::mpsc::Sender<VideoWorkerEvent>,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let player = VideoPlayer::with_budget(Arc::clone(&budget));
        #[cfg(feature = "video")]
        let player = {
            let mut player = player;
            player.set_cancel_flag(Arc::clone(&cancel));
            player
        };
        #[cfg(not(feature = "video"))]
        let _ = &cancel;
        Self {
            budget,
            player,
            events,
            frames,
            cancel,
            generation: 0,
            completed_generation: None,
            sequence: 0,
            pending_commands: std::collections::VecDeque::new(),
            pending_publications: std::collections::VecDeque::new(),
            tick_retry_at: None,
        }
    }

    fn enqueue_command(&mut self, command: VideoWorkerCommand) -> WorkerControl {
        match command {
            VideoWorkerCommand::Shutdown => return WorkerControl::Shutdown,
            VideoWorkerCommand::BudgetSuspend => {
                #[cfg(feature = "video")]
                self.player.pause_for_budget();
                #[cfg(not(feature = "video"))]
                self.player.pause_lifecycle();
                if self.has_pending_work() {
                    return self.defer_publication();
                }
                self.tick_retry_at = None;
                return WorkerControl::Continue;
            }
            VideoWorkerCommand::Suspend { generation } => {
                self.generation = generation;
                self.pending_commands.clear();
                self.pending_publications.clear();
                self.player.pause_lifecycle();
                self.cancel.store(true, Ordering::Relaxed);
                self.tick_retry_at = None;
                return WorkerControl::Continue;
            }
            VideoWorkerCommand::Work(command) => {
                self.pending_commands.push_back(command);
                // A transport command supersedes a deferred decode tick, but
                // never an older publication waiting for its consumer.
                if !self.frames.waits_for_consumer() {
                    self.tick_retry_at = None;
                }
                self.drain_commands()
            }
        }
    }

    fn drain_commands(&mut self) -> WorkerControl {
        if !self.pending_publications.is_empty() {
            let control = self.publish_oldest();
            if control == WorkerControl::Shutdown || self.tick_retry_at.is_some() {
                return control;
            }
        }
        while self.tick_retry_at.is_none() {
            let Some(command) = self.pending_commands.pop_front() else {
                break;
            };
            if self.execute_command(command) == WorkerControl::Shutdown {
                return WorkerControl::Shutdown;
            }
        }
        WorkerControl::Continue
    }

    fn execute_command(&mut self, admitted: AdmittedVideoCommand) -> WorkerControl {
        let AdmittedVideoCommand { command, permit } = admitted;
        let restarts_playback = matches!(&command, VideoCommand::Restart)
            || (matches!(&command, VideoCommand::Play)
                && self.player.state() == PlaybackState::Finished);
        let reports_transport = matches!(
            &command,
            VideoCommand::Play | VideoCommand::Restart | VideoCommand::Pause
        );
        if let Err(error) = permit.ensure_admitted() {
            return if reports_transport {
                self.fail_transport(error.to_string())
            } else {
                self.fail(error.to_string())
            };
        }
        self.cancel.store(false, Ordering::Relaxed);
        match command {
            VideoCommand::OpenLocal {
                path,
                generation: next_generation,
            } => {
                self.generation = next_generation;
                let mut replacement = VideoPlayer::with_budget(Arc::clone(&self.budget));
                #[cfg(feature = "video")]
                replacement.set_cancel_flag(Arc::clone(&self.cancel));
                self.cancel.store(false, Ordering::Relaxed);
                let result = replacement.open_with_permit(&path, &permit);
                self.player = replacement;
                if !publish_open_result(
                    result,
                    &self.player,
                    &self.frames,
                    &self.events,
                    self.generation,
                    &mut self.sequence,
                ) {
                    return WorkerControl::Shutdown;
                }
            }
            VideoCommand::OpenStream {
                video_url,
                audio_url,
                generation: next_generation,
            } => {
                self.generation = next_generation;
                let mut replacement = VideoPlayer::with_budget(Arc::clone(&self.budget));
                #[cfg(feature = "video")]
                replacement.set_cancel_flag(Arc::clone(&self.cancel));
                self.cancel.store(false, Ordering::Relaxed);
                let result =
                    replacement.open_stream_with_permit(&video_url, audio_url.as_deref(), &permit);
                self.player = replacement;
                if !publish_open_result(
                    result,
                    &self.player,
                    &self.frames,
                    &self.events,
                    self.generation,
                    &mut self.sequence,
                ) {
                    return WorkerControl::Shutdown;
                }
            }
            VideoCommand::Play => {
                if let Err(error) = self.player.play_with_permit(&permit) {
                    if let Some(PlaybackBudgetError::Exhausted { retry_after }) =
                        error.downcast_ref::<PlaybackBudgetError>()
                    {
                        #[cfg(feature = "video")]
                        self.player.pause_for_budget();
                        #[cfg(not(feature = "video"))]
                        self.player.pause_lifecycle();
                        self.pending_commands.push_front(AdmittedVideoCommand {
                            command: VideoCommand::Play,
                            permit,
                        });
                        self.tick_retry_at = Some(self.budget.now() + *retry_after);
                        return WorkerControl::Continue;
                    }
                    return self.fail_transport(error.to_string());
                }
            }
            VideoCommand::Restart => {
                if let Err(error) = self.player.play_with_permit(&permit) {
                    return self.fail_transport(error.to_string());
                }
            }
            VideoCommand::Pause => {
                if let Err(error) = self.player.pause_with_permit(&permit) {
                    return self.fail_transport(error.to_string());
                }
            }
            VideoCommand::Stop {
                generation: next_generation,
            } => {
                self.generation = next_generation;
                if let Err(error) = self.player.stop_with_permit(&permit) {
                    return self.fail(error.to_string());
                }
            }
            VideoCommand::Seek {
                position,
                generation: next_generation,
            } => {
                self.generation = next_generation;
                self.cancel.store(false, Ordering::Relaxed);
                match self.player.seek_and_decode_with_permit(position, &permit) {
                    Ok(frame) => {
                        self.sequence = self.sequence.saturating_add(1);
                        let snapshot = VideoSnapshot::from_player(&self.player);
                        self.frames
                            .publish(frame, snapshot, self.generation, self.sequence);
                        if self
                            .events
                            .send(VideoWorkerEvent::Seeked {
                                generation: self.generation,
                                sequence: self.sequence,
                                snapshot,
                            })
                            .is_err()
                        {
                            return WorkerControl::Shutdown;
                        }
                    }
                    Err(error) => return self.fail(error.to_string()),
                }
            }
            VideoCommand::SetSpeed { rate } => {
                if let Err(error) = self.player.set_speed_with_permit(rate, &permit) {
                    return self.fail(error.to_string());
                }
            }
        }
        if reports_transport && self.publish_transport() == WorkerControl::Shutdown {
            return WorkerControl::Shutdown;
        }
        if restarts_playback {
            self.completed_generation = None;
        }
        WorkerControl::Continue
    }

    fn retry(&mut self) -> WorkerControl {
        let now = self.budget.now();
        if self.tick_retry_at.is_some_and(|retry_at| now >= retry_at) {
            self.tick_retry_at = None;
            if !self.pending_commands.is_empty() {
                return self.drain_commands();
            }
            return self.advance();
        }
        WorkerControl::Continue
    }

    fn advance(&mut self) -> WorkerControl {
        if self
            .tick_retry_at
            .is_some_and(|retry_at| self.budget.now() < retry_at)
        {
            return WorkerControl::Continue;
        }
        self.tick_retry_at = None;
        if !self.pending_publications.is_empty() {
            return self.publish_oldest();
        }
        if self.player.state() == PlaybackState::Finished
            && self.completed_generation == Some(self.generation)
        {
            return WorkerControl::Continue;
        }
        if self.frames.waits_for_consumer() {
            return self.defer_publication();
        }
        match self.player.advance_and_decode() {
            Ok(PlaybackAdvance::Decoded(frame)) => {
                if frame.is_none() && self.player.state() != PlaybackState::Finished {
                    return WorkerControl::Continue;
                }
                let snapshot = VideoSnapshot::from_player(&self.player);
                self.pending_publications
                    .push_back(PendingPublication { frame, snapshot });
                self.publish_oldest()
            }
            #[cfg(feature = "video")]
            Ok(PlaybackAdvance::RetryAfter(delay)) => {
                self.tick_retry_at = Some(self.budget.now() + delay);
                WorkerControl::Continue
            }
            Err(error) => self.fail(error.to_string()),
        }
    }

    fn defer_publication(&mut self) -> WorkerControl {
        let retry_at = self.budget.now() + DECODE_POLL_INTERVAL;
        self.tick_retry_at.get_or_insert(retry_at);
        WorkerControl::Continue
    }

    /// Publish the oldest decoded result only after its own charge succeeds.
    /// A successful publication is also the resume point, so retry never emits
    /// the same frame twice and a one-unit allowance cannot starve publication.
    fn publish_oldest(&mut self) -> WorkerControl {
        if self.pending_publications.is_empty() {
            return WorkerControl::Continue;
        }
        if self.frames.waits_for_consumer() {
            return self.defer_publication();
        }
        if let Err(error) = self.budget.charge(PlaybackWork::WorkerSnapshot) {
            match error {
                PlaybackBudgetError::Exhausted { retry_after } => {
                    #[cfg(feature = "video")]
                    self.player.pause_for_budget();
                    #[cfg(not(feature = "video"))]
                    self.player.pause_lifecycle();
                    self.tick_retry_at = Some(self.budget.now() + retry_after);
                    return WorkerControl::Continue;
                }
                #[cfg(test)]
                PlaybackBudgetError::InvalidConfig => {
                    return self.fail(error.to_string());
                }
                PlaybackBudgetError::InvalidPermit => {
                    return self.fail(error.to_string());
                }
            }
        }
        #[cfg(feature = "video")]
        self.player.resume_after_budget();
        let Some(publication) = self.pending_publications.pop_front() else {
            return WorkerControl::Continue;
        };
        self.sequence = self.sequence.saturating_add(1);
        if publication.snapshot.state == PlaybackState::Finished {
            if self
                .events
                .send(VideoWorkerEvent::Completed {
                    generation: self.generation,
                    sequence: self.sequence,
                    snapshot: publication.snapshot,
                })
                .is_err()
            {
                return WorkerControl::Shutdown;
            }
            self.completed_generation = Some(self.generation);
        } else {
            self.frames.publish(
                publication.frame,
                publication.snapshot,
                self.generation,
                self.sequence,
            );
        }
        WorkerControl::Continue
    }

    fn publish_transport(&mut self) -> WorkerControl {
        self.sequence = self.sequence.saturating_add(1);
        if self
            .events
            .send(VideoWorkerEvent::TransportState {
                generation: self.generation,
                sequence: self.sequence,
                snapshot: VideoSnapshot::from_player(&self.player),
            })
            .is_err()
        {
            return WorkerControl::Shutdown;
        }
        WorkerControl::Continue
    }

    fn fail_transport(&mut self, error: String) -> WorkerControl {
        let control = self.fail(error);
        if control == WorkerControl::Shutdown {
            control
        } else {
            self.publish_transport()
        }
    }

    fn fail(&mut self, error: String) -> WorkerControl {
        self.player.pause_lifecycle();
        self.sequence = self.sequence.saturating_add(1);
        if self
            .events
            .send(VideoWorkerEvent::Failed {
                generation: self.generation,
                sequence: self.sequence,
                error,
            })
            .is_err()
        {
            return WorkerControl::Shutdown;
        }
        WorkerControl::Continue
    }

    fn next_retry_at(&self) -> Option<Instant> {
        self.tick_retry_at
    }

    fn is_playing(&self) -> bool {
        self.player.is_playing()
    }

    fn has_pending_work(&self) -> bool {
        !self.pending_commands.is_empty()
            || !self.pending_publications.is_empty()
            || self.tick_retry_at.is_some()
            || self.frames.waits_for_consumer()
    }
}

fn run_video_worker(
    commands: std::sync::mpsc::Receiver<VideoWorkerCommand>,
    events: std::sync::mpsc::Sender<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    cancel: Arc<AtomicBool>,
    budget: Arc<PlaybackBudget>,
) {
    let mut worker = VideoWorker::new(budget, frames, events, cancel);
    loop {
        if worker.retry() == WorkerControl::Shutdown {
            break;
        }
        let retry_at = worker.next_retry_at();
        let received = if let Some(retry_at) = retry_at {
            commands.recv_timeout(retry_at.saturating_duration_since(worker.budget.now()))
        } else if worker.is_playing() || worker.has_pending_work() {
            commands.recv_timeout(DECODE_POLL_INTERVAL)
        } else {
            match commands.recv() {
                Ok(command) => Ok(command),
                Err(_) => break,
            }
        };
        match received {
            Ok(command) => {
                if worker.enqueue_command(command) == WorkerControl::Shutdown {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if retry_at.is_none() && worker.advance() == WorkerControl::Shutdown {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

// ── FFmpeg-backed implementation ──────────────────────────────────────────

#[cfg(feature = "video")]
mod ffmpeg_impl {
    use super::{
        AUDIO_LEAD, AudioReading, DecodeOutcome, DecodedFrame, PlaybackAuthorization,
        PlaybackPermit, PlaybackWork, RateChange, charge_inner, media_elapsed,
    };

    #[allow(unsafe_code)]
    mod ffmpeg_interrupt;
    pub(super) use ffmpeg_interrupt::CancelableInput;

    fn stream_origin_ms(start_time: i64, time_base: ffmpeg::Rational) -> Option<i64> {
        (start_time != ffmpeg::ffi::AV_NOPTS_VALUE)
            .then(|| start_time.rescale(time_base, (1, 1000)))
    }

    fn common_origin_ms(video: Option<i64>, audio: Option<Option<i64>>) -> i64 {
        match (video, audio) {
            (Some(video), Some(Some(audio))) => video.min(audio),
            (Some(video), None) => video,
            _ => 0,
        }
    }

    fn normalized_frame_ms(source_ms: i64, origin_ms: i64) -> Option<u64> {
        u64::try_from(source_ms.saturating_sub(origin_ms)).ok()
    }

    pub(super) fn stable_cursor_sample(
        mut read_len: impl FnMut() -> usize,
        mut read_position: impl FnMut() -> Duration,
    ) -> Option<(usize, Duration)> {
        for _ in 0..3 {
            let before = read_len();
            let position = read_position();
            let after = read_len();
            if before == after {
                return Some((after, position));
            }
        }
        None
    }

    fn seek_timestamp_us(target: Duration, origin_ms: i64) -> i64 {
        let target_us = i128::try_from(target.as_micros()).unwrap_or(i128::MAX);
        let timestamp = i128::from(origin_ms)
            .saturating_mul(1_000)
            .saturating_add(target_us);
        i64::try_from(timestamp).unwrap_or_else(|_| if timestamp < 0 { i64::MIN } else { i64::MAX })
    }

    pub(super) fn validated_frame_bytes(width: u32, height: u32) -> anyhow::Result<usize> {
        if width == 0 || height == 0 {
            return Err(anyhow::anyhow!(
                "video frame has zero dimension: {width}x{height}"
            ));
        }
        let max_dimension = hkask_media::media_limits::MAX_VIDEO_FRAME_DIMENSION;
        if width > max_dimension || height > max_dimension {
            return Err(anyhow::anyhow!(
                "video frame dimension {width}x{height} exceeds limit {max_dimension}"
            ));
        }
        let bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| anyhow::anyhow!("video frame size overflows: {width}x{height}"))?;
        usize::try_from(bytes)
            .map_err(|_| anyhow::anyhow!("video frame size does not fit in memory: {bytes} bytes"))
    }
    use std::path::Path;
    use std::time::{Duration, Instant};

    use ffmpeg::Rescale;
    use ffmpeg_next as ffmpeg;

    /// The audio output format every stream is resampled to: packed f32,
    /// stereo, 48 kHz — a fixed format keeps the rodio `SamplesBuffer`
    /// construction trivial.
    const AUDIO_RATE: u32 = 48_000;

    /// Samples buffered before one rodio append: 100ms of stereo f32. See
    /// `AudioPipeline::pending_samples` for why appends are chunked. The
    /// chunk size must exceed the 4ms worker and 8ms foreground poll gaps:
    /// the pending buffer only flushes during pump calls, so a smaller chunk
    /// starves the output between ticks (audible stutter; measurable
    /// starvation in the streaming e2e test).
    const APPEND_CHUNK_SAMPLES: usize = (AUDIO_RATE as usize) / 10 * 2;

    /// Every FFmpeg 8.x demuxer except the network-manifest ones (`hls`,
    /// `dash`, `webm_dash_manifest`), as a `format_whitelist` value. A URL can
    /// serve HLS/DASH content under any extension and content type, so the
    /// demuxer whitelist — not the URL extension — is the enforcement point.
    /// Generated from the vendored FFmpeg 8.1 build's `av_demuxer_iterate`.
    const NETWORK_SAFE_DEMUXERS: &str = concat!(
        "3dostr,3g2,3gp,4xm,aa,aac,aax,ac3,ac4,ace,acm,act,adf,adp,ads,adx,aea,afc,aiff,aix,alaw,alias_pix,alp,amr,amrnb,amrwb,anm,apac,apc,ape,apm,apng,aptx,aptx_hd,apv,aqtitle,argo_asf,argo_brp,argo_cvg,asf,asf_o,ass,ast,au,av1,avi,avr,avs,avs2,avs3,bethsoftvid,bfi,bfstm,bin,bink,binka,bit,bitpacked,bmp_pipe,bmv,boa,bonk,brender_pix,brstm,c93,caf,cavsvideo,cdg,cdxl,cine,codec2,codec2raw,cri_pipe,data,daud,dcstr,dds_pipe,derf,dfa,dfpwm,",
        "dhav,dirac,dnxhd,dpx_pipe,dsf,dsicin,dss,dts,dtshd,dv,dvbsub,dvbtxt,dxa,ea,eac3,ea_cdata,epaf,evc,exr_pipe,f32be,f32le,f64be,f64le,ffmetadata,film_cpk,filmstrip,fits,flac,flic,flv,frm,fsb,fwse,g722,g723_1,g726,g726le,g728,g729,gdv,gem_pipe,genh,gif,gif_pipe,gsm,gxf,h261,h263,h264,hca,hcom,hdr_pipe,hevc,hnm,hxvs,iamf,ico,idcin,idf,iff,ifv,ilbc,image2,image2pipe,ingenient,ipmovie,ipu,ircam,iss,iv8,ivf,ivr,j2k_pipe,jacosub,jpegls_pipe,jpeg_pipe,jpegxl_anim,jpegxl_pipe,jpegxs_pipe,jv,",
        "kux,kvag,laf,lc3,live_flv,lmlm4,loas,lrc,luodat,lvf,lxf,m4a,m4v,matroska,mca,mcc,mgsts,microdvd,mj2,mjpeg,mjpeg_2000,mlp,mlv,mm,mmf,mods,moflex,mov,mp3,mp4,mpc,mpc8,mpeg,mpegts,mpegtsraw,mpegvideo,mpjpeg,mpl2,mpsub,msf,msnwctcp,msp,mtaf,mtv,mulaw,musx,mv,mvi,mxf,mxg,nc,nistsphere,nsp,nsv,nut,nuv,obu,ogg,oma,osq,paf,pam_pipe,pbm_pipe,pcx_pipe,pdv,pfm_pipe,pgm_pipe,pgmyuv_pipe,pgx_pipe,phm_pipe,photocd_pipe,pictor_pipe,pjs,pmp,png_pipe,pp_bnk,ppm_pipe,psd_pipe,psxstr,pva,",
        "pvf,qcp,qdraw_pipe,qoa,qoi_pipe,r3d,rawvideo,rcwt,realtext,redspark,rka,rl2,rm,roq,rpl,rsd,rso,s16be,s16le,s24be,s24le,s32be,s32le,s337m,s8,sami,sbc,sbg,scc,scd,sdns,sdr2,sds,sdx,ser,sga,sgi_pipe,shn,siff,simbiosis_imx,sln,smjpeg,smk,smush,sol,sox,spdif,stl,subviewer,subviewer1,sunrast_pipe,sup,svag,svg_pipe,svs,swf,tak,tedcaptions,thp,tiertexseq,tiff_pipe,tmv,truehd,tta,tty,txd,ty,u16be,u16le,u24be,u24le,u32be,u32le,u8,usm,v210,v210x,vag,vbn_pipe,vc1,",
        "vc1test,vidc,vividas,vivo,vmd,vobsub,voc,vpk,vplayer,vqf,vvc,w64,wady,wav,wavarc,wc3movie,webm,webp_pipe,webvtt,wsaud,wsd,wsvqa,wtv,wv,wve,xa,xbin,xbm_pipe,xmd,xmv,xpm_pipe,xvag,xwd_pipe,xwma,yop,yuv4mpegpipe",
    );

    fn demuxer_whitelist() -> &'static str {
        NETWORK_SAFE_DEMUXERS
    }

    /// Minimum libavformat known to honor `format_whitelist` and
    /// `max_redirects`. Older libraries silently ignore those options.
    pub(super) const MIN_LIBAVFORMAT_VERSION: u32 = (62 << 16) | (12 << 8) | 100;

    pub(super) fn ensure_ffmpeg_enforces_network_guards(version: u32) -> anyhow::Result<()> {
        if version < MIN_LIBAVFORMAT_VERSION {
            return Err(anyhow::anyhow!(
                "network media playback requires FFmpeg 8.1+ (libavformat 62.12+); \
                 the linked library is too old to enforce redirect and manifest guards"
            ));
        }
        Ok(())
    }

    /// Open an FFmpeg input with HTTP redirects and network-manifest demuxers
    /// disabled.
    ///
    /// `streaming::validate_network_url` admits the URL the caller supplied, but
    /// FFmpeg's `http` protocol follows 3xx responses internally, so a public
    /// media URL could redirect the decoder to loopback, link-local, or a
    /// private-network service (SSRF). The non-FFmpeg media path already refuses
    /// redirects (`media_widget.rs` uses `RedirectPolicy::NoFollow`); this is the
    /// matching enforcement point for the decoder. FFmpeg 8.x exposes the
    /// `max_redirects` AVOption on its HTTP protocol; setting it to zero makes
    /// the first redirect fail with `EIO` instead of opening the new location.
    ///
    /// Scheme detection uses the URL parser, not the raw prefix: FFmpeg accepts
    /// non-canonical spellings such as `http:/host` and `http:host`, and a
    /// prefix check would leave those redirects enabled.
    ///
    /// Local files receive the same `format_whitelist`: a caller-selected
    /// `.m3u8`/`.mpd` must not re-enable the network-manifest demuxer that the
    /// URL path just excluded. `max_redirects` is an HTTP protocol option and
    /// is only added for network sources.
    pub(super) fn open_input(
        path: &Path,
        cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> anyhow::Result<CancelableInput> {
        // Both local and network inputs need this: a local manifest can make
        // the demuxer fetch segment URIs, so the version gate must precede the
        // local-path branch as well.
        ensure_ffmpeg_enforces_network_guards(ffmpeg::format::version())?;
        let mut options = ffmpeg::Dictionary::new();
        options.set("format_whitelist", demuxer_whitelist());
        let canonical = path.to_str().and_then(canonical_http_url);
        if canonical.is_some() {
            options.set("max_redirects", "0");
            // Bound a stalled network read even if the cancel flag is not
            // set (microseconds, the unit FFmpeg's protocol options use).
            options.set("rw_timeout", "30000000");
        }
        // Hand FFmpeg the canonical string, not the caller's raw spelling:
        // its URL parser disagrees with the `url` crate on backslashes and
        // userinfo, so the raw form could connect to a different host than
        // the one validation admitted.
        let open_path = canonical.as_deref().map(Path::new).unwrap_or(path);
        ffmpeg_interrupt::CancelableInput::open(open_path, options, cancel)
            .map_err(|error| anyhow::anyhow!(error))
    }

    /// Canonicalize an HTTP(S) URL with the same parser the SSRF guard uses,
    /// returning the string FFmpeg will see. FFmpeg's own `av_url_split`
    /// disagrees with the `url` crate on backslashes and userinfo, so passing
    /// the original spelling could send the request to a different host than
    /// the one validation admitted.
    pub(super) fn canonical_http_url(raw: &str) -> Option<String> {
        let parsed = url::Url::parse(raw).ok()?;
        matches!(parsed.scheme(), "http" | "https").then(|| parsed.to_string())
    }

    /// FFmpeg-backed video + audio decoder.
    ///
    /// Video: decodes any format FFmpeg supports (MP4, WebM, MKV, AV1, H.264,
    /// HEVC, etc.) to BGRA via `libswscale` (adapted from the proven pattern
    /// in Oxide browser's `video.rs` (Apache-2.0) and `iced_video_player`
    /// (MIT)).
    ///
    /// Audio: a separate FFmpeg input context (the same source for local
    /// files and progressive URLs; the resolver's audio-only URL for DASH
    /// sources), decoded and resampled to packed f32 stereo 48 kHz via
    /// libswresample, queued on a rodio `Player` as the playback clock
    /// advances. The `MixerDeviceSink` is stored to keep the audio device
    /// alive for the decoder's lifetime.
    pub struct VideoDecoderInner {
        input: ffmpeg_interrupt::CancelableInput,
        video_stream_index: usize,
        decoder: ffmpeg::decoder::Video,
        scaler: ffmpeg::software::scaling::Context,
        time_base: ffmpeg::Rational,
        duration_ms: u64,
        video_input_eof: bool,
        video_decoder_eof: bool,
        /// Raw timestamp origin shared with the audio pipeline at open.
        stream_origin_ms: i64,
        pending_video_frame: Option<TimedFrame<DecodedFrame>>,
        ready_video_frames: std::collections::VecDeque<DecodedFrame>,
        discard_before_ms: u64,
        video_resume: Option<VideoResume>,
        audio: Option<AudioPipeline>,
    }

    struct TimedFrame<T> {
        pts_ms: u64,
        frame: T,
    }

    enum VideoResume {
        Scale(TimedFrame<ffmpeg::util::frame::video::Video>),
        Copy(TimedFrame<ffmpeg::util::frame::video::Video>),
        ReadPacket,
        SendPacket(ffmpeg::Packet),
        SendEof,
    }

    /// The audio half of the decoder — its own demuxer, decoder, resampler,
    /// and output device.
    pub(super) struct AudioPipeline {
        input: ffmpeg_interrupt::CancelableInput,
        stream_index: usize,
        time_base: ffmpeg::Rational,
        decoder: ffmpeg::decoder::Audio,
        resampler: ffmpeg::software::resampling::Context,
        // Kept alive: dropping the device sink closes the audio output.
        _device_sink: rodio::MixerDeviceSink,
        player: rodio::Player,
        /// After a seek, demuxers may resume at an earlier keyframe. Audio
        /// frames before this media timestamp are discarded instead of replayed.
        discard_before_ms: u64,
        /// Samples buffered toward the next player append. Buffering to
        /// `APPEND_CHUNK_SAMPLES` avoids one output source per resampled frame.
        pending_samples: Vec<f32>,
        input_eof: bool,
        decoder_eof: bool,
        /// Playback rate, mirroring the rodio Player's speed so `consumed()`
        /// can convert its wall-equivalent `get_pos()` back to media time.
        speed: f32,
        /// Rate waiting for the current output queue to drain before it can be
        /// applied without seeking across a live chunk boundary.
        pending_speed: Option<(f32, PlaybackPermit)>,
        /// Rolling audio clock: completed media time plus the small set of
        /// chunk durations still queued on the player.
        audio_clock: AudioClock,
        /// Normalized output-clock base for this open/seek generation.
        media_origin: Duration,
        generation: u64,
        #[cfg(test)]
        first_retained_source_ms: Option<i64>,
        #[cfg(test)]
        first_retained_media_ms: Option<u64>,
        #[cfg(test)]
        appended_chunks: Vec<Vec<f32>>,
        #[cfg(test)]
        virtual_consumed: Option<Duration>,

        resume: Option<AudioResume>,
        append_pending: bool,
        pump_target: Option<u64>,
    }

    /// Successful input/output is stored here before the next charge, making
    /// every exhaustion boundary resumable without repeating consumed work.
    enum AudioResume {
        Frame(AudioFrameResume),
        StartGap {
            frame: ffmpeg::frame::Audio,
            remaining_ms: u64,
        },
        ReadPacket,
        SendPacket(ffmpeg::Packet),
        SendEof,
    }

    /// One resampled output frame and the per-channel samples already covered
    /// by the continuous output timeline.
    struct OutputFrame {
        frame: ffmpeg::frame::Audio,
        skip_samples: usize,
    }

    enum AudioFrameResume {
        Resample(OutputFrame),
        Copy {
            frame: OutputFrame,
            delay: Option<ffmpeg::software::resampling::Delay>,
            guard: u8,
        },
        Flush {
            delay: Option<ffmpeg::software::resampling::Delay>,
            guard: u8,
            skip_samples: usize,
        },
        FlushCopy {
            frame: OutputFrame,
            delay: Option<ffmpeg::software::resampling::Delay>,
            guard: u8,
        },
        Complete,
    }

    /// Bounded audio-clock state. Completed chunks collapse into one
    /// accumulator; only the live queue retains per-chunk durations, so a
    /// long playback does not keep an ever-growing history. Interior
    /// mutability keeps the existing `&self` position/audio-clock reads.
    #[derive(Default)]
    pub(super) struct AudioClock {
        completed: std::cell::Cell<Duration>,
        queued: std::cell::RefCell<std::collections::VecDeque<Duration>>,
    }

    impl AudioClock {
        pub(super) fn push(&self, duration: Duration) {
            self.queued.borrow_mut().push_back(duration);
        }

        pub(super) fn clear(&self) {
            self.completed.set(Duration::ZERO);
            self.queued.borrow_mut().clear();
        }

        /// Move chunks the player has finished out of the live queue.
        fn sync_completed(&self, queued_sources: usize) {
            let mut queued = self.queued.borrow_mut();
            while queued.len() > queued_sources {
                let Some(completed) = queued.pop_front() else {
                    break;
                };
                self.completed
                    .set(self.completed.get().saturating_add(completed));
            }
        }

        pub(super) fn consumed(&self, queued_sources: usize, position: Duration) -> Duration {
            self.sync_completed(queued_sources);
            let mut consumed = self.completed.get();
            if queued_sources > 0 {
                consumed = consumed.saturating_add(position);
            }
            consumed
        }

        pub(super) fn appended_total(&self) -> Duration {
            self.queued
                .borrow()
                .iter()
                .fold(self.completed.get(), |total, duration| {
                    total.saturating_add(*duration)
                })
        }

        #[cfg(test)]
        pub(super) fn queued_len(&self) -> usize {
            self.queued.borrow().len()
        }
    }

    impl VideoDecoderInner {
        /// Open a video source (local path or direct stream URL) plus an
        /// optional separate audio source. `audio_source` is `Some` for
        /// DASH streams where the video URL carries no audio; `None` opens
        /// audio from the same source as the video.
        pub fn open(
            video_source: &Path,
            audio_source: Option<&Path>,
            cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        ) -> anyhow::Result<Self> {
            ffmpeg::init()
                .map_err(|error| anyhow::anyhow!("failed to initialize FFmpeg: {error}"))?;

            let input = open_input(video_source, cancel.clone())
                .map_err(|error| anyhow::anyhow!("failed to open video source: {error}"))?;

            let stream = input
                .streams()
                .best(ffmpeg::media::Type::Video)
                .ok_or_else(|| anyhow::anyhow!("no video stream found"))?;
            let video_stream_index = stream.index();
            let time_base = stream.time_base();
            let video_origin_ms = stream_origin_ms(stream.start_time(), time_base);

            let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
                .map_err(|error| anyhow::anyhow!("failed to create codec context: {error}"))?;
            let decoder = context
                .decoder()
                .video()
                .map_err(|error| anyhow::anyhow!("failed to open video decoder: {error}"))?;

            let width = decoder.width();
            let height = decoder.height();
            validated_frame_bytes(width, height)?;

            // BGRA, not RGBA: GPUI's RenderImage upload path expects BGRA (its
            // own asset loader converts RGBA→BGRA before building frames —
            // see the swap in gpui's img.rs). Feeding RGBA swaps red/blue.
            let scaler = ffmpeg::software::scaling::context::Context::get(
                decoder.format(),
                width,
                height,
                ffmpeg::format::Pixel::BGRA,
                width,
                height,
                ffmpeg::software::scaling::flag::Flags::BILINEAR,
            )
            .map_err(|error| anyhow::anyhow!("failed to create scaler: {error}"))?;

            let duration_ms = if input.duration() > 0 {
                input.duration().rescale(
                    ffmpeg::Rational::new(1, ffmpeg::ffi::AV_TIME_BASE),
                    (1, 1000),
                ) as u64
            } else {
                0
            };

            let audio_source_was_explicit = audio_source.is_some();
            let audio_source = audio_source.unwrap_or(video_source);
            // An explicit audio URL that fails to open is an ERROR, not a
            // silent downgrade: DASH sources carry no audio in the video
            // URL, so a failed audio open means the requirement (sound) is
            // unmet. Only an implicit same-source audio lookup may degrade
            // to silent (the source may genuinely have no audio stream).
            let (audio, audio_origin_ms) = match AudioPipeline::open(audio_source, cancel) {
                Ok((audio, origin_ms)) => (Some(audio), Some(origin_ms)),
                Err(error) => {
                    if audio_source_was_explicit {
                        return Err(anyhow::anyhow!(
                            "failed to open audio stream {}: {error} — \
                             refusing to play silent video from a DASH source",
                            audio_source.display()
                        ));
                    }
                    log::warn!(
                        "hkask-media-widget: audio pipeline unavailable for {}: {error} \
                         — playing video without sound",
                        audio_source.display()
                    );
                    (None, None)
                }
            };
            let stream_origin_ms = common_origin_ms(video_origin_ms, audio_origin_ms);

            Ok(Self {
                input,
                video_stream_index,
                decoder,
                scaler,
                time_base,
                duration_ms,
                video_input_eof: false,
                video_decoder_eof: false,
                stream_origin_ms,
                pending_video_frame: None,
                ready_video_frames: std::collections::VecDeque::new(),
                discard_before_ms: 0,
                video_resume: None,
                audio,
            })
        }

        #[cfg(any(feature = "video", test))]
        #[must_use]
        pub(super) fn has_audio(&self) -> bool {
            self.audio.is_some()
        }

        /// One coherent output-cursor observation, if the queue stayed stable while sampling.
        #[must_use]
        pub fn audio_reading(&self, observed_at: Instant) -> Option<AudioReading> {
            self.audio
                .as_ref()
                .and_then(|audio| audio.reading(observed_at))
        }

        #[cfg(test)]
        pub fn set_virtual_audio_consumed(&mut self, consumed: Duration) {
            if let Some(audio) = &mut self.audio {
                audio.set_virtual_consumed(consumed);
            }
        }

        #[cfg(test)]
        pub fn set_real_output_position(&self, position: Duration) -> anyhow::Result<()> {
            if let Some(audio) = &self.audio {
                return audio.set_real_output_position(position);
            }
            Ok(())
        }

        #[cfg(test)]
        pub fn first_retained_audio_source_ms(&self) -> Option<Duration> {
            let millis = self.audio.as_ref()?.first_retained_source_ms?;
            u64::try_from(millis)
                .ok()
                .map(|millis| Duration::from_millis(millis))
        }

        #[cfg(test)]
        pub fn first_retained_audio_media_ms(&self) -> Option<Duration> {
            self.audio
                .as_ref()?
                .first_retained_media_ms
                .map(|millis| Duration::from_millis(millis))
        }

        #[cfg(test)]
        pub fn audio_covered_until(&self) -> Option<Duration> {
            Some(self.audio.as_ref()?.covered_until())
        }

        #[cfg(test)]
        pub fn audio_appended_chunks(&self) -> Option<&[Vec<f32>]> {
            Some(self.audio.as_ref()?.appended_chunks.as_slice())
        }

        #[cfg(test)]
        #[must_use]
        pub fn audio_queue_len(&self) -> Option<usize> {
            self.audio.as_ref().map(|audio| audio.player.len())
        }

        #[cfg(test)]
        pub fn append_silence_chunk_for_test(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.append_silence_chunk_for_test();
            }
        }

        #[cfg(test)]
        pub fn drain_audio_output_for_test(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.drain_output_for_test();
            }
        }

        /// Total appended audio time — chunks that reached the output
        /// player, consumed or not. The drain-proof form of
        /// `audio_queue_len`: an instantaneous queue length races the
        /// output device's drain speed.
        #[cfg(test)]
        #[must_use]
        pub fn audio_appended(&self) -> Option<Duration> {
            self.audio.as_ref().map(AudioPipeline::appended_total)
        }

        pub fn duration(&self) -> Duration {
            Duration::from_millis(self.duration_ms)
        }

        /// Reset both streams after a seek (or stop): demuxer seeks, decoder
        /// flushes, a fresh resampler (libswresample carries buffered state
        /// across seeks otherwise), and drop any queued audio. The caller
        /// resumes output only after fresh samples are available.
        pub fn reset_after_seek(
            &mut self,
            target: Duration,
            permit: &PlaybackPermit,
        ) -> anyhow::Result<()> {
            permit.ensure_work(PlaybackWork::Seek)?;
            let timestamp_us = seek_timestamp_us(target, self.stream_origin_ms);
            if let Err(error) = self.input.seek(timestamp_us, ..) {
                log::warn!("video seek to {target:?} failed: {error}");
            }
            self.decoder.flush();
            self.video_input_eof = false;
            self.video_decoder_eof = false;
            self.pending_video_frame = None;
            self.ready_video_frames.clear();
            self.discard_before_ms = target.as_millis() as u64;
            self.video_resume = None;
            if let Some(audio) = &mut self.audio {
                audio.reset_after_seek(target, self.stream_origin_ms, permit)?;
            }
            Ok(())
        }

        /// Align a newly opened audio pipeline to the first presented frame.
        pub fn anchor_audio_at(
            &mut self,
            target: Duration,
            permit: &PlaybackPermit,
        ) -> anyhow::Result<()> {
            permit.ensure_work(PlaybackWork::Open)?;
            if let Some(audio) = &mut self.audio {
                audio.reset_after_seek(target, self.stream_origin_ms, permit)?;
            }
            Ok(())
        }

        pub fn pause_audio(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.player.pause();
            }
        }

        /// Forward the playback rate to the audio output. The shared timeline
        /// reads the output cursor at the same rate (rodio reports wall time
        /// under its Speed wrapper, scaled back to media time per read).
        pub fn set_speed(
            &mut self,
            rate: f32,
            permit: &PlaybackPermit,
        ) -> anyhow::Result<RateChange> {
            if let Some(audio) = &mut self.audio {
                return audio.set_speed(rate, permit);
            }
            Ok(RateChange::Applied)
        }

        pub fn apply_pending_speed_if_drained(&mut self) -> anyhow::Result<()> {
            if let Some(audio) = &mut self.audio {
                audio.apply_pending_speed_if_drained()?;
            }
            Ok(())
        }

        pub fn resume_audio(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.player.play();
            }
        }

        /// Queue audio up to `target` on the playback clock.
        pub fn pump_audio_until(
            &mut self,
            target: Duration,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<Option<Duration>> {
            if let Some(audio) = &mut self.audio {
                return audio.pump_until(target, self.stream_origin_ms, authorization);
            }
            Ok(None)
        }

        #[must_use]
        pub fn video_finished(&self) -> bool {
            self.video_decoder_eof
                && self.ready_video_frames.is_empty()
                && self.pending_video_frame.is_none()
        }

        #[must_use]
        pub fn presentation_finished(&self) -> bool {
            self.video_finished() && self.audio.as_ref().is_none_or(AudioPipeline::is_finished)
        }

        /// Decode the first video frame due at `target`, preserving source order.
        ///
        /// Decoder output is always drained before another packet is sent.
        /// Packet EOF is flushed through the decoder so delayed frames remain
        /// visible; temporary `EAGAIN` is a pending observation, not failure.
        pub fn decode_first_frame(
            &mut self,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<DecodeOutcome> {
            self.decode_frame(None, authorization)
        }

        pub fn decode_frame_at(
            &mut self,
            target: Duration,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<DecodeOutcome> {
            self.decode_frame(Some(target), authorization)
        }

        fn decode_frame(
            &mut self,
            target: Option<Duration>,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<DecodeOutcome> {
            let target_ms = target.map(|target| target.as_millis() as u64);
            if let Some(pending) = self.pending_video_frame.take() {
                if target_ms.is_none() {
                    return Ok(DecodeOutcome::Frame(pending.frame));
                }
                if target_ms.is_some_and(|target_ms| pending.pts_ms > target_ms) {
                    self.pending_video_frame = Some(pending);
                    return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                }
                self.ready_video_frames.push_back(pending.frame);
            }

            loop {
                if let Some(resume) = self.video_resume.take() {
                    match resume {
                        VideoResume::Scale(timed) => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::FrameScale)?
                            {
                                self.video_resume = Some(VideoResume::Scale(timed));
                                return Ok(DecodeOutcome::RetryAfter(delay));
                            }
                            let frame = self.scale_frame(&timed.frame)?;
                            self.video_resume = Some(VideoResume::Copy(TimedFrame {
                                pts_ms: timed.pts_ms,
                                frame,
                            }));
                        }
                        VideoResume::Copy(timed) => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::FrameCopy)?
                            {
                                self.video_resume = Some(VideoResume::Copy(timed));
                                return Ok(DecodeOutcome::RetryAfter(delay));
                            }
                            let frame =
                                self.copy_frame(&timed.frame, Duration::from_millis(timed.pts_ms))?;
                            if target_ms.is_none() {
                                return Ok(DecodeOutcome::Frame(frame));
                            }
                            if target_ms.is_some_and(|target_ms| timed.pts_ms > target_ms) {
                                self.pending_video_frame = Some(TimedFrame {
                                    pts_ms: timed.pts_ms,
                                    frame,
                                });
                                return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                            }
                            self.ready_video_frames.push_back(frame);
                        }
                        VideoResume::ReadPacket => {
                            if self.video_input_eof {
                                return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                            }
                            let mut packet = ffmpeg::Packet::empty();
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketRead)?
                            {
                                self.video_resume = Some(VideoResume::ReadPacket);
                                return Ok(DecodeOutcome::RetryAfter(delay));
                            }
                            match packet.read(&mut self.input) {
                                Ok(()) if packet.stream() != self.video_stream_index => {
                                    self.video_resume = Some(VideoResume::ReadPacket);
                                }
                                Ok(()) => {
                                    self.video_resume = Some(VideoResume::SendPacket(packet));
                                }
                                Err(ffmpeg::Error::Eof) => {
                                    self.video_input_eof = true;
                                    self.video_resume = Some(VideoResume::SendEof);
                                }
                                Err(ffmpeg::Error::Other { errno })
                                    if errno == ffmpeg::error::EAGAIN =>
                                {
                                    self.video_resume = Some(VideoResume::ReadPacket);
                                    return Ok(self.take_ready_frame(DecodeOutcome::Pending));
                                }
                                Err(error) => {
                                    return Err(anyhow::anyhow!(
                                        "video packet read error: {error}"
                                    ));
                                }
                            }
                        }
                        VideoResume::SendPacket(packet) => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketSend)?
                            {
                                self.video_resume = Some(VideoResume::SendPacket(packet));
                                return Ok(DecodeOutcome::RetryAfter(delay));
                            }
                            self.decoder
                                .send_packet(&packet)
                                .map_err(|error| anyhow::anyhow!("video send error: {error}"))?;
                        }
                        VideoResume::SendEof => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketSend)?
                            {
                                self.video_resume = Some(VideoResume::SendEof);
                                return Ok(DecodeOutcome::RetryAfter(delay));
                            }
                            self.decoder.send_eof().map_err(|error| {
                                anyhow::anyhow!("video EOF flush error: {error}")
                            })?;
                        }
                    }
                    continue;
                }

                let mut decoded = ffmpeg::util::frame::video::Video::empty();
                if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameReceive)? {
                    return Ok(DecodeOutcome::RetryAfter(delay));
                }
                match self.decoder.receive_frame(&mut decoded) {
                    Ok(()) => {
                        let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                        let source_frame_ms = pts.rescale(self.time_base, (1, 1000));
                        let Some(frame_ms) =
                            normalized_frame_ms(source_frame_ms, self.stream_origin_ms)
                        else {
                            continue;
                        };
                        if frame_ms < self.discard_before_ms {
                            continue;
                        }
                        self.discard_before_ms = 0;
                        self.video_resume = Some(VideoResume::Scale(TimedFrame {
                            pts_ms: frame_ms,
                            frame: decoded,
                        }));
                        continue;
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.video_decoder_eof = true;
                        return Ok(self.take_ready_frame(DecodeOutcome::EndOfStream));
                    }
                    Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                        self.video_resume = Some(VideoResume::ReadPacket);
                    }
                    Err(error) => {
                        return Err(anyhow::anyhow!("video receive error: {error}"));
                    }
                }
            }
        }

        fn take_ready_frame(&mut self, empty: DecodeOutcome) -> DecodeOutcome {
            match self.ready_video_frames.pop_front() {
                Some(frame) => DecodeOutcome::Frame(frame),
                None => empty,
            }
        }

        fn scale_frame(
            &mut self,
            decoded: &ffmpeg::util::frame::video::Video,
        ) -> anyhow::Result<ffmpeg::util::frame::video::Video> {
            let mut bgra_frame = ffmpeg::util::frame::video::Video::empty();
            self.scaler
                .run(decoded, &mut bgra_frame)
                .map_err(|error| anyhow::anyhow!("scale error: {error}"))?;
            Ok(bgra_frame)
        }

        fn copy_frame(
            &self,
            bgra_frame: &ffmpeg::util::frame::video::Video,
            presentation_time: Duration,
        ) -> anyhow::Result<DecodedFrame> {
            let width = bgra_frame.width();
            let height = bgra_frame.height();
            let frame_bytes = validated_frame_bytes(width, height)?;
            let stride = bgra_frame.stride(0);
            let width_bytes = usize::try_from(width)
                .ok()
                .and_then(|width| width.checked_mul(4))
                .ok_or_else(|| anyhow::anyhow!("video row size overflows: {width}x{height}"))?;
            let mut bgra = Vec::new();
            bgra.try_reserve_exact(frame_bytes).map_err(|error| {
                anyhow::anyhow!("failed to reserve {frame_bytes} video-frame bytes: {error}")
            })?;
            for row in 0..height as usize {
                let start = row
                    .checked_mul(stride)
                    .ok_or_else(|| anyhow::anyhow!("video row offset overflows"))?;
                let end = start
                    .checked_add(width_bytes)
                    .ok_or_else(|| anyhow::anyhow!("video row end overflows"))?;
                let source = bgra_frame.data(0).get(start..end).ok_or_else(|| {
                    anyhow::anyhow!(
                        "scaled video frame is shorter than its declared geometry: \
                         row={row} stride={stride} width={width} height={height}"
                    )
                })?;
                bgra.extend_from_slice(source);
            }
            Ok(DecodedFrame {
                width,
                height,
                bgra,
                presentation_time,
            })
        }
    }

    impl AudioPipeline {
        /// Open the audio source and set up decode → resample → output.
        /// Errors when the source has no audio stream (the caller decides
        /// whether that is fatal — for the video decoder it is not).
        fn open(
            source: &Path,
            cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
        ) -> anyhow::Result<(Self, Option<i64>)> {
            let input = open_input(source, cancel)
                .map_err(|error| anyhow::anyhow!("failed to open audio source: {error}"))?;

            let stream = input
                .streams()
                .best(ffmpeg::media::Type::Audio)
                .ok_or_else(|| anyhow::anyhow!("no audio stream found"))?;
            let stream_index = stream.index();
            let time_base = stream.time_base();
            let origin_ms = stream_origin_ms(stream.start_time(), time_base);

            let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
                .map_err(|error| {
                    anyhow::anyhow!("failed to create audio codec context: {error}")
                })?;
            let decoder = context
                .decoder()
                .audio()
                .map_err(|error| anyhow::anyhow!("failed to open audio decoder: {error}"))?;

            let resampler = Self::build_resampler(&decoder)
                .map_err(|error| anyhow::anyhow!("failed to create audio resampler: {error}"))?;

            let mut device_sink = rodio::DeviceSinkBuilder::open_default_sink()
                .map_err(|error| anyhow::anyhow!("failed to open audio output stream: {error}"))?;
            device_sink.log_on_drop(false);
            let mixer = device_sink.mixer();
            let player = rodio::Player::connect_new(mixer);
            // Start paused: audio must not sound until the operator presses
            // Play.
            player.pause();

            Ok((
                Self {
                    input,
                    stream_index,
                    time_base,
                    decoder,
                    resampler,
                    _device_sink: device_sink,
                    player,
                    discard_before_ms: 0,
                    pending_samples: Vec::new(),
                    input_eof: false,
                    decoder_eof: false,
                    speed: 1.0,
                    pending_speed: None,
                    audio_clock: AudioClock::default(),
                    media_origin: Duration::ZERO,
                    generation: 0,
                    #[cfg(test)]
                    first_retained_source_ms: None,
                    #[cfg(test)]
                    first_retained_media_ms: None,
                    #[cfg(test)]
                    appended_chunks: Vec::new(),
                    #[cfg(test)]
                    virtual_consumed: None,

                    resume: None,
                    append_pending: false,
                    pump_target: None,
                },
                origin_ms,
            ))
        }

        fn build_resampler(
            decoder: &ffmpeg::decoder::Audio,
        ) -> Result<ffmpeg::software::resampling::Context, ffmpeg::Error> {
            ffmpeg::software::resampling::Context::get(
                decoder.format(),
                ffmpeg::util::channel_layout::ChannelLayout::default(
                    decoder.channels().max(1) as i32
                ),
                decoder.rate(),
                ffmpeg::format::Sample::F32(ffmpeg::format::sample::Type::Packed),
                ffmpeg::util::channel_layout::ChannelLayout::STEREO,
                AUDIO_RATE,
            )
        }

        /// Relative output cursor within the current seek generation.
        fn consumed(&self) -> Option<Duration> {
            #[cfg(test)]
            if let Some(consumed) = self.virtual_consumed {
                return Some(consumed.saturating_sub(self.media_origin));
            }
            self.consumed_from_sources().map(|(consumed, _)| consumed)
        }

        fn consumed_from_sources(&self) -> Option<(Duration, usize)> {
            let (queued_sources, output_position) =
                stable_cursor_sample(|| self.player.len(), || self.player.get_pos())?;
            // get_pos() is wall-equivalent under rodio's Speed wrapper
            // (media / rate): scale back to media time for the shared timeline.
            let position = if queued_sources > 0 {
                media_elapsed(output_position, self.speed)
            } else {
                Duration::ZERO
            };
            Some((
                self.audio_clock.consumed(queued_sources, position),
                queued_sources,
            ))
        }

        fn reading(&self, observed_at: Instant) -> Option<AudioReading> {
            #[cfg(test)]
            if let Some(consumed) = self.virtual_consumed {
                let relative = consumed.saturating_sub(self.media_origin);
                let queued = self.audio_clock.appended_total().saturating_sub(relative);
                return Some(AudioReading {
                    consumed: self.media_origin + relative,
                    queued,
                    queued_sources: usize::from(!queued.is_zero()),
                    finished: self.is_finished(),
                    generation: self.generation,
                    rate: self.speed,
                    observed_at,
                });
            }

            let (relative, queued_sources) = self.consumed_from_sources()?;
            let queued = self.audio_clock.appended_total().saturating_sub(relative);
            Some(AudioReading {
                consumed: self.media_origin + relative,
                queued,
                queued_sources,
                finished: self.is_finished(),
                generation: self.generation,
                rate: self.speed,
                observed_at,
            })
        }

        #[cfg(test)]
        fn set_virtual_consumed(&mut self, consumed: Duration) {
            self.virtual_consumed = Some(consumed);
        }

        #[cfg(test)]
        fn set_real_output_position(&self, position: Duration) -> anyhow::Result<()> {
            self.player
                .try_seek(position)
                .map_err(|error| anyhow::anyhow!("rodio cursor seek failed: {error}"))
        }

        /// Set the playback rate on the output player and mirror it for
        /// `consumed()`. Speed survives seeks on the player (`clear()` keeps
        /// its rate); only a fresh open resets it to 1.0.
        fn set_speed(&mut self, rate: f32, permit: &PlaybackPermit) -> anyhow::Result<RateChange> {
            permit.ensure_work(PlaybackWork::Command)?;
            if !rate.is_finite() || rate <= 0.0 {
                return Err(anyhow::anyhow!("playback rate must be finite and positive"));
            }
            if self.speed == rate {
                self.pending_speed = None;
                return Ok(RateChange::Applied);
            }
            #[cfg(test)]
            if self.virtual_consumed.is_some() {
                self.pending_speed = None;
                self.player.set_speed(rate);
                self.speed = rate;
                return Ok(RateChange::Applied);
            }
            if !self.player.is_paused() && self.player.len() > 0 {
                self.pending_speed = Some((rate, *permit));
                return Ok(RateChange::Pending);
            }
            self.pending_speed = None;
            self.apply_speed_now(rate)?;
            Ok(RateChange::Applied)
        }

        fn apply_speed_now(&mut self, rate: f32) -> anyhow::Result<()> {
            let was_paused = self.player.is_paused();
            self.player.pause();
            let result = (|| {
                if self.player.len() == 0 {
                    self.player.set_speed(rate);
                    self.speed = rate;
                    return Ok(());
                }

                let old_position = self.player.get_pos();
                // A paused source cannot change chunks while this barrier and
                // the following rate/cursor rebase are applied.
                self.player.try_seek(old_position).map_err(|error| {
                    anyhow::anyhow!("failed to sample audio cursor for rate change: {error}")
                })?;
                if self.player.len() == 0 {
                    self.player.set_speed(rate);
                    self.speed = rate;
                    return Ok(());
                }

                let barrier_position = self.player.get_pos();
                let chunk_media = media_elapsed(barrier_position, self.speed);
                let output_position = chunk_media.div_f32(rate);
                self.player.set_speed(rate);
                // Speed.try_seek multiplies this wall-equivalent position by
                // the new rate, preserving media consumed at the old rate.
                if let Err(error) = self.player.try_seek(output_position) {
                    self.player.set_speed(self.speed);
                    return match self.player.try_seek(barrier_position) {
                        Ok(()) => Err(anyhow::anyhow!(
                            "failed to rebase audio cursor at new rate: {error}"
                        )),
                        Err(rollback_error) => Err(anyhow::anyhow!(
                            "failed to rebase audio cursor at new rate: {error}; rollback failed: {rollback_error}"
                        )),
                    };
                }
                self.speed = rate;
                Ok(())
            })();
            if !was_paused {
                self.player.play();
            }
            result
        }

        pub(super) fn apply_pending_speed_if_drained(&mut self) -> anyhow::Result<()> {
            if self.player.len() > 0 {
                return Ok(());
            }
            let Some((rate, permit)) = self.pending_speed else {
                return Ok(());
            };
            permit.ensure_work(PlaybackWork::Command)?;
            self.pending_speed = None;
            self.player.set_speed(rate);
            self.speed = rate;
            Ok(())
        }

        /// Total appended audio time — every chunk that reached the
        /// output player, consumed or not.
        #[cfg(test)]
        fn appended_total(&self) -> Duration {
            self.audio_clock.appended_total()
        }

        fn reset_after_seek(
            &mut self,
            target: Duration,
            origin_ms: i64,
            permit: &PlaybackPermit,
        ) -> anyhow::Result<()> {
            permit.ensure_admitted()?;
            let timestamp_us = seek_timestamp_us(target, origin_ms);
            if let Err(error) = self.input.seek(timestamp_us, ..) {
                log::warn!("audio seek to {target:?} failed: {error}");
            }
            self.decoder.flush();
            self.player.clear();
            self.discard_before_ms = target.as_millis() as u64;
            self.pending_samples.clear();
            self.input_eof = false;
            self.decoder_eof = false;
            self.audio_clock.clear();
            #[cfg(test)]
            {
                self.first_retained_source_ms = None;
                self.first_retained_media_ms = None;
                self.appended_chunks.clear();
            }

            self.media_origin = target;
            self.generation = self.generation.wrapping_add(1);
            #[cfg(test)]
            if self.virtual_consumed.is_some() {
                self.virtual_consumed = Some(target);
            }
            self.resume = None;
            self.append_pending = false;
            self.pump_target = None;
            // Rebuild the resampler from the decoder's (unchanged)
            // parameters — swr has no reset, and stale buffered samples
            // from before the seek would play as a glitch.
            if let Ok(resampler) = Self::build_resampler(&self.decoder) {
                self.resampler = resampler;
            }
            self.apply_pending_speed_if_drained()?;
            Ok(())
        }

        fn sample_duration(samples: usize) -> Duration {
            Duration::from_secs_f64(samples as f64 / 2.0 / AUDIO_RATE as f64)
        }

        fn buffered_duration(&self) -> Duration {
            self.audio_clock
                .appended_total()
                .saturating_add(Self::sample_duration(self.pending_samples.len()))
        }

        fn covered_until(&self) -> Duration {
            self.media_origin.saturating_add(self.buffered_duration())
        }

        fn covered_until_ms(&self) -> u64 {
            self.covered_until().as_millis() as u64
        }

        /// Required decode high-water mark from one snapshot: the requested
        /// playback target, or actual consumed media position plus the lead
        /// when a fast output device has drained the queue. This remains
        /// independent of the rebased reported position, so a clock rebase
        /// cannot starve audio.
        pub(super) fn pump_target_ms(
            requested: Duration,
            covered_until_ms: u64,
            queued: Duration,
        ) -> u64 {
            let consumed_absolute_ms = covered_until_ms.saturating_sub(queued.as_millis() as u64);
            (requested.as_millis() as u64)
                .max(consumed_absolute_ms.saturating_add(AUDIO_LEAD.as_millis() as u64))
        }

        /// Demux, decode, resample, and queue audio until the queued samples
        /// cover `target` on the playback clock. EOF flushes both the decoder
        /// and the final partial sample chunk.
        fn pump_until(
            &mut self,
            target: Duration,
            origin_ms: i64,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<Option<Duration>> {
            self.apply_pending_speed_if_drained()?;
            if self.pending_speed.is_some() {
                return Ok(None);
            }
            let target_ms = match self.pump_target {
                Some(target_ms) => target_ms,
                None => {
                    // Keep one high-water snapshot across retries. Recomputing
                    // from a fast-draining sink could otherwise decode to EOF.
                    let Some(consumed) = self.consumed() else {
                        return Ok(None);
                    };
                    let buffered = self.buffered_duration();
                    let queued = buffered.saturating_sub(consumed);
                    let covered_until_ms =
                        self.media_origin.saturating_add(buffered).as_millis() as u64;
                    let target_ms = Self::pump_target_ms(target, covered_until_ms, queued);
                    self.pump_target = Some(target_ms);
                    target_ms
                }
            };
            match self.pump_until_target(target_ms, origin_ms, authorization) {
                Ok(Some(delay)) => Ok(Some(delay)),
                Ok(None) => {
                    self.pump_target = None;
                    Ok(None)
                }
                Err(error) => {
                    self.pump_target = None;
                    Err(error)
                }
            }
        }

        fn pump_until_target(
            &mut self,
            target_ms: u64,
            origin_ms: i64,
            authorization: PlaybackAuthorization<'_>,
        ) -> anyhow::Result<Option<Duration>> {
            loop {
                if self.append_pending {
                    if let Some(delay) = charge_inner(authorization, PlaybackWork::AudioAppend)? {
                        return Ok(Some(delay));
                    }
                    self.flush_pending_samples();
                    self.append_pending = false;
                }

                if (self.decoder_eof && self.resume.is_none())
                    || self.covered_until_ms() >= target_ms
                {
                    return Ok(None);
                }

                if let Some(resume) = self.resume.take() {
                    match resume {
                        AudioResume::Frame(frame) => match frame {
                            AudioFrameResume::Resample(output) => {
                                let OutputFrame {
                                    frame: decoded,
                                    skip_samples,
                                } = output;
                                if let Some(delay) =
                                    charge_inner(authorization, PlaybackWork::AudioResample)?
                                {
                                    self.resume = Some(AudioResume::Frame(
                                        AudioFrameResume::Resample(OutputFrame {
                                            frame: decoded,
                                            skip_samples,
                                        }),
                                    ));
                                    return Ok(Some(delay));
                                }
                                let mut resampled = ffmpeg::frame::Audio::empty();
                                let delay = self.resampler.run(&decoded, &mut resampled).map_err(
                                    |error| anyhow::anyhow!("audio resample error: {error}"),
                                )?;
                                self.resume = Some(AudioResume::Frame(AudioFrameResume::Copy {
                                    frame: OutputFrame {
                                        frame: resampled,
                                        skip_samples,
                                    },
                                    delay,
                                    guard: 0,
                                }));
                            }
                            AudioFrameResume::Copy {
                                frame:
                                    OutputFrame {
                                        frame,
                                        skip_samples,
                                    },
                                delay,
                                guard,
                            } => {
                                if frame.samples() > 0
                                    && let Some(retry) =
                                        charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                                {
                                    self.resume =
                                        Some(AudioResume::Frame(AudioFrameResume::Copy {
                                            frame: OutputFrame {
                                                frame,
                                                skip_samples,
                                            },
                                            delay,
                                            guard,
                                        }));
                                    return Ok(Some(retry));
                                }
                                let skip_samples = self.buffer_frame(&frame, skip_samples)?;
                                self.resume =
                                    Some(AudioResume::Frame(if delay.is_some() && guard < 64 {
                                        AudioFrameResume::Flush {
                                            delay,
                                            guard,
                                            skip_samples,
                                        }
                                    } else {
                                        AudioFrameResume::Complete
                                    }));
                            }
                            AudioFrameResume::Flush {
                                delay,
                                guard,
                                skip_samples,
                            } => {
                                if let Some(retry) =
                                    charge_inner(authorization, PlaybackWork::AudioResample)?
                                {
                                    self.resume =
                                        Some(AudioResume::Frame(AudioFrameResume::Flush {
                                            delay,
                                            guard,
                                            skip_samples,
                                        }));
                                    return Ok(Some(retry));
                                }
                                let mut drained = ffmpeg::frame::Audio::empty();
                                let delay =
                                    self.resampler.flush(&mut drained).map_err(|error| {
                                        anyhow::anyhow!("audio resample flush error: {error}")
                                    })?;
                                self.resume =
                                    Some(AudioResume::Frame(AudioFrameResume::FlushCopy {
                                        frame: OutputFrame {
                                            frame: drained,
                                            skip_samples,
                                        },
                                        delay,
                                        guard,
                                    }));
                            }
                            AudioFrameResume::FlushCopy {
                                frame:
                                    OutputFrame {
                                        frame,
                                        skip_samples,
                                    },
                                delay,
                                guard,
                            } => {
                                if frame.samples() > 0
                                    && let Some(retry) =
                                        charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                                {
                                    self.resume =
                                        Some(AudioResume::Frame(AudioFrameResume::FlushCopy {
                                            frame: OutputFrame {
                                                frame,
                                                skip_samples,
                                            },
                                            delay,
                                            guard,
                                        }));
                                    return Ok(Some(retry));
                                }
                                let skip_samples = self.buffer_frame(&frame, skip_samples)?;
                                let guard = guard.saturating_add(1);
                                self.resume =
                                    Some(AudioResume::Frame(if delay.is_some() && guard < 64 {
                                        AudioFrameResume::Flush {
                                            delay,
                                            guard,
                                            skip_samples,
                                        }
                                    } else {
                                        AudioFrameResume::Complete
                                    }));
                            }
                            AudioFrameResume::Complete => {
                                self.resume = None;
                            }
                        },
                        AudioResume::StartGap {
                            frame,
                            remaining_ms,
                        } => {
                            let samples_per_ms = 2 * (AUDIO_RATE as usize / 1_000);
                            let max_chunk_ms = (APPEND_CHUNK_SAMPLES / samples_per_ms) as u64;
                            let chunk_ms = remaining_ms.min(max_chunk_ms);
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::AudioSampleCopy)?
                            {
                                self.resume = Some(AudioResume::StartGap {
                                    frame,
                                    remaining_ms,
                                });
                                return Ok(Some(delay));
                            }
                            let additional = usize::try_from(chunk_ms)
                                .ok()
                                .and_then(|millis| millis.checked_mul(samples_per_ms))
                                .ok_or_else(|| {
                                    anyhow::anyhow!("audio start-gap sample count overflows")
                                })?;
                            let new_len = self
                                .pending_samples
                                .len()
                                .checked_add(additional)
                                .ok_or_else(|| {
                                    anyhow::anyhow!("audio start-gap buffer length overflows")
                                })?;
                            self.pending_samples.try_reserve_exact(additional).map_err(
                                |error| {
                                    anyhow::anyhow!("failed to buffer audio start gap: {error}")
                                },
                            )?;
                            self.pending_samples.resize(new_len, 0.0);
                            self.append_pending = true;
                            self.resume = Some(if remaining_ms == chunk_ms {
                                AudioResume::Frame(AudioFrameResume::Resample(OutputFrame {
                                    frame,
                                    skip_samples: 0,
                                }))
                            } else {
                                AudioResume::StartGap {
                                    frame,
                                    remaining_ms: remaining_ms - chunk_ms,
                                }
                            });
                        }
                        AudioResume::ReadPacket => {
                            if self.input_eof {
                                return Ok(None);
                            }
                            let mut packet = ffmpeg::Packet::empty();
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketRead)?
                            {
                                self.resume = Some(AudioResume::ReadPacket);
                                return Ok(Some(delay));
                            }
                            match packet.read(&mut self.input) {
                                Ok(()) if packet.stream() != self.stream_index => {
                                    self.resume = Some(AudioResume::ReadPacket);
                                }
                                Ok(()) => {
                                    self.resume = Some(AudioResume::SendPacket(packet));
                                }
                                Err(ffmpeg::Error::Eof) => {
                                    self.input_eof = true;
                                    self.resume = Some(AudioResume::SendEof);
                                }
                                Err(ffmpeg::Error::Other { errno })
                                    if errno == ffmpeg::error::EAGAIN =>
                                {
                                    self.resume = Some(AudioResume::ReadPacket);
                                    return Ok(None);
                                }
                                Err(error) => {
                                    return Err(anyhow::anyhow!(
                                        "audio packet read error: {error}"
                                    ));
                                }
                            }
                        }
                        AudioResume::SendPacket(packet) => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketSend)?
                            {
                                self.resume = Some(AudioResume::SendPacket(packet));
                                return Ok(Some(delay));
                            }
                            self.decoder
                                .send_packet(&packet)
                                .map_err(|error| anyhow::anyhow!("audio send error: {error}"))?;
                        }
                        AudioResume::SendEof => {
                            if let Some(delay) =
                                charge_inner(authorization, PlaybackWork::PacketSend)?
                            {
                                self.resume = Some(AudioResume::SendEof);
                                return Ok(Some(delay));
                            }
                            self.decoder.send_eof().map_err(|error| {
                                anyhow::anyhow!("audio EOF flush error: {error}")
                            })?;
                        }
                    }
                    continue;
                }

                let mut decoded = ffmpeg::frame::Audio::empty();
                if let Some(delay) = charge_inner(authorization, PlaybackWork::FrameReceive)? {
                    return Ok(Some(delay));
                }
                match self.decoder.receive_frame(&mut decoded) {
                    Ok(()) => {
                        let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                        let source_frame_ms = pts.rescale(self.time_base, (1, 1000));
                        let Some(frame_ms) = normalized_frame_ms(source_frame_ms, origin_ms) else {
                            continue;
                        };
                        if frame_ms < self.discard_before_ms {
                            continue;
                        }
                        self.discard_before_ms = 0;
                        let covered_until_ms = self.covered_until_ms();
                        let start_gap_ms = frame_ms.saturating_sub(covered_until_ms);
                        let overlap_ms = covered_until_ms.saturating_sub(frame_ms);
                        let skip_samples = usize::try_from(overlap_ms)
                            .ok()
                            .and_then(|millis| millis.checked_mul(AUDIO_RATE as usize / 1_000))
                            .ok_or_else(|| {
                                anyhow::anyhow!("audio overlap sample count overflows")
                            })?;
                        #[cfg(test)]
                        if self.first_retained_source_ms.is_none() {
                            self.first_retained_source_ms = Some(source_frame_ms);
                            self.first_retained_media_ms = Some(frame_ms);
                        }
                        self.resume = Some(if start_gap_ms > 0 {
                            AudioResume::StartGap {
                                frame: decoded,
                                remaining_ms: start_gap_ms,
                            }
                        } else {
                            AudioResume::Frame(AudioFrameResume::Resample(OutputFrame {
                                frame: decoded,
                                skip_samples,
                            }))
                        });
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.decoder_eof = true;
                        self.append_pending = !self.pending_samples.is_empty();
                    }
                    Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                        self.resume = Some(AudioResume::ReadPacket);
                    }
                    Err(error) => {
                        return Err(anyhow::anyhow!("audio receive error: {error}"));
                    }
                }
            }
        }

        fn buffer_frame(
            &mut self,
            frame: &ffmpeg::frame::Audio,
            skip_samples: usize,
        ) -> anyhow::Result<usize> {
            let remaining = copy_frame_samples(&mut self.pending_samples, frame, skip_samples)?;
            self.append_pending = !self.pending_samples.is_empty()
                && (self.pending_samples.len() >= APPEND_CHUNK_SAMPLES || self.player.len() == 0);
            Ok(remaining)
        }

        fn flush_pending_samples(&mut self) {
            if self.pending_samples.is_empty() {
                return;
            }
            let samples = std::mem::take(&mut self.pending_samples);
            #[cfg(test)]
            self.appended_chunks.push(samples.clone());
            let duration = Self::sample_duration(samples.len());
            self.audio_clock.push(duration);
            self.player.append(rodio::buffer::SamplesBuffer::new(
                std::num::NonZero::new(2).expect("nonzero channel count"),
                std::num::NonZero::new(AUDIO_RATE).expect("nonzero sample rate"),
                samples,
            ));
        }

        #[cfg(test)]
        fn append_silence_chunk_for_test(&mut self) {
            self.pending_samples = vec![0.0; APPEND_CHUNK_SAMPLES];
            self.flush_pending_samples();
        }

        #[cfg(test)]
        fn drain_output_for_test(&mut self) {
            self.player.clear();
            self.audio_clock.consumed(0, Duration::ZERO);
        }

        fn is_finished(&self) -> bool {
            if self.decoder_eof
                && self.resume.is_none()
                && !self.append_pending
                && self.pending_samples.is_empty()
            {
                #[cfg(test)]
                if let Some(consumed) = self.virtual_consumed {
                    return consumed.saturating_sub(self.media_origin)
                        >= self.audio_clock.appended_total();
                }
                return self.player.empty();
            }
            false
        }
    }

    /// Copy the non-overlapping part of one resampled frame into the persistent
    /// append buffer, returning any overlap still to skip. The caller charges
    /// this step before entry and charges the append separately.
    fn copy_frame_samples(
        pending_samples: &mut Vec<f32>,
        frame: &ffmpeg::frame::Audio,
        skip_samples: usize,
    ) -> anyhow::Result<usize> {
        if frame.samples() == 0 {
            return Ok(skip_samples);
        }
        let skipped = skip_samples.min(frame.samples());
        if skipped == frame.samples() {
            return Ok(skip_samples - skipped);
        }
        // Packed f32: copy only valid interleaved samples, never plane padding.
        let channels = usize::from(frame.channels());
        let skip_bytes = skipped
            .checked_mul(channels)
            .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()))
            .ok_or_else(|| anyhow::anyhow!("audio overlap byte count overflows"))?;
        let valid_bytes = (frame.samples() - skipped)
            .checked_mul(channels)
            .and_then(|samples| samples.checked_mul(std::mem::size_of::<f32>()))
            .ok_or_else(|| anyhow::anyhow!("audio frame sample count overflows"))?;
        let required = skip_bytes
            .checked_add(valid_bytes)
            .ok_or_else(|| anyhow::anyhow!("audio frame byte count overflows"))?;
        let bytes = frame.data(0);
        let valid = bytes.get(skip_bytes..required).ok_or_else(|| {
            anyhow::anyhow!(
                "audio frame plane is shorter than its samples: bytes={} required={required}",
                bytes.len()
            )
        })?;
        for chunk in valid.chunks_exact(4) {
            pending_samples.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        Ok(skip_samples - skipped)
    }
}

#[cfg(feature = "video")]
use ffmpeg_impl::VideoDecoderInner;

// A vendored build that does not enable `video` compiles the stub decoder —
// every `open()` then fails with "video decode is not enabled" while FFmpeg
// is still compiled in (wasted build time, silently broken playback). This
// shipped once: `vendored` listed the ffmpeg deps but not `video`.
#[cfg(all(feature = "vendored", not(feature = "video")))]
compile_error!("the `vendored` feature must enable `video` (see [features] in Cargo.toml)");

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::Duration;

    #[cfg(feature = "video")]
    fn opus_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-opus.mp4")
    }

    fn playback_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-lifecycle.mp4")
    }

    #[cfg(feature = "video")]
    fn nonzero_pts_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-nonzero-pts.mp4")
    }

    fn default_test_budget() -> Arc<PlaybackBudget> {
        Arc::new(PlaybackBudget::new(PlaybackBudgetConfig::default()).expect("valid test budget"))
    }

    fn test_video_player() -> VideoPlayer {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        VideoPlayer::with_budget(manual_budget(1_000_000, Duration::from_secs(60), &now))
    }

    #[cfg(feature = "video")]
    fn manual_video_player(
        cap: u64,
        window: Duration,
        now: &std::sync::Arc<std::sync::Mutex<std::time::Instant>>,
    ) -> VideoPlayer {
        let budget = manual_budget(cap, window, now);
        let clock_now = Arc::clone(now);
        VideoPlayer::with_clocks(budget, move || *clock_now.lock().expect("test clock lock"))
    }

    #[cfg(feature = "video")]
    fn advance_with_refills(
        player: &mut VideoPlayer,
        now: &std::sync::Arc<std::sync::Mutex<std::time::Instant>>,
    ) -> Option<DecodedFrame> {
        for _ in 0..512 {
            match player.advance_and_decode().expect("playback advance") {
                PlaybackAdvance::Decoded(frame) => return frame,
                PlaybackAdvance::RetryAfter(delay) => {
                    assert!(!delay.is_zero());
                    *now.lock().expect("test clock lock") += delay;
                }
            }
        }
        panic!("playback did not resume after 512 manual-clock refills")
    }

    #[cfg(feature = "video")]
    fn record_frame(frames: &mut Vec<Duration>, frame: Option<DecodedFrame>) {
        if let Some(frame) = frame {
            assert!(
                frames
                    .last()
                    .is_none_or(|previous| frame.presentation_time > *previous),
                "frame PTS moved backward or duplicated: {:?} after {:?}",
                frame.presentation_time,
                frames.last()
            );
            frames.push(frame.presentation_time);
        }
    }

    #[cfg(feature = "video")]
    #[allow(clippy::disallowed_methods)]
    fn ffprobe_streams(path: &std::path::Path) -> serde_json::Value {
        let output = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_type,start_time,avg_frame_rate,r_frame_rate",
                "-of",
                "json",
            ])
            .arg(path)
            .output()
            .expect("ffprobe runs");
        assert!(output.status.success(), "ffprobe failed for {path:?}");
        serde_json::from_slice(&output.stdout).expect("ffprobe JSON")
    }

    #[cfg(feature = "video")]
    fn stream_start_time(path: &std::path::Path, codec_type: &str) -> Duration {
        let metadata = ffprobe_streams(path);
        let stream = metadata["streams"]
            .as_array()
            .expect("stream array")
            .iter()
            .find(|stream| stream["codec_type"] == codec_type)
            .expect("requested stream");
        Duration::from_secs_f64(
            stream["start_time"]
                .as_str()
                .expect("start timestamp")
                .parse()
                .expect("numeric start timestamp"),
        )
    }

    #[cfg(feature = "video")]
    fn fixture_frame_interval(path: &std::path::Path) -> Duration {
        let metadata = ffprobe_streams(path);
        let stream = metadata["streams"]
            .as_array()
            .expect("stream array")
            .iter()
            .find(|stream| stream["codec_type"] == "video")
            .expect("video stream");
        let rate = stream["avg_frame_rate"]
            .as_str()
            .filter(|rate| *rate != "0/0")
            .or_else(|| stream["r_frame_rate"].as_str())
            .expect("frame rate");
        let (numerator, denominator) = rate.split_once('/').expect("rational frame rate");
        let numerator: f64 = numerator.parse().expect("frame-rate numerator");
        let denominator: f64 = denominator.parse().expect("frame-rate denominator");
        Duration::from_secs_f64(denominator / numerator)
    }

    #[cfg(feature = "video")]
    fn timestamp_discontinuity_fixture(
        dir: &std::path::Path,
        name: &str,
        first_duration: &str,
        second_duration: &str,
        second_offset: &str,
    ) -> std::path::PathBuf {
        let path = dir.join(name);
        let first = format!("sine=frequency=1000:duration={first_duration}");
        let second = format!("sine=frequency=2000:duration={second_duration}");
        let filter = format!(
            "[1:a]asetpts=PTS-STARTPTS[a];[2:a]asetpts=PTS-STARTPTS{second_offset}/TB[b];[a][b]concat=n=2:v=0:a=1[aout]"
        );
        #[allow(clippy::disallowed_methods)]
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=0.6:size=64x64:rate=10",
                "-f",
                "lavfi",
                "-i",
                first.as_str(),
                "-f",
                "lavfi",
                "-i",
                second.as_str(),
                "-filter_complex",
                filter.as_str(),
                "-map",
                "0:v",
                "-map",
                "[aout]",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(
            output.status.success(),
            "fixture generation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        path
    }

    #[cfg(feature = "video")]
    fn nonzero_av_origins_fixture(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("nonzero-av-origins.mp4");
        #[allow(clippy::disallowed_methods)]
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-itsoffset",
                "1",
                "-i",
                "testsrc=duration=2:size=64x64:rate=10",
                "-f",
                "lavfi",
                "-itsoffset",
                "2",
                "-i",
                "sine=frequency=1000:duration=2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(
            output.status.success(),
            "fixture generation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        path
    }

    #[cfg(feature = "video")]
    fn appended_samples(player: &VideoPlayer) -> Vec<f32> {
        player
            .decoder
            .as_ref()
            .and_then(ffmpeg_impl::VideoDecoderInner::audio_appended_chunks)
            .expect("audio chunks")
            .iter()
            .flatten()
            .copied()
            .collect()
    }

    #[cfg(feature = "video")]
    fn audio_covered_until(player: &VideoPlayer) -> Duration {
        player
            .decoder
            .as_ref()
            .and_then(ffmpeg_impl::VideoDecoderInner::audio_covered_until)
            .expect("covered audio time")
    }

    #[cfg(feature = "video")]
    fn assert_av_bound(frame: &DecodedFrame, reading: &AudioReading, frame_interval: Duration) {
        let residual = frame.presentation_time.abs_diff(reading.consumed);
        assert!(
            residual <= frame_interval + reading.queued,
            "two-sided A/V residual {residual:?} exceeds fixture frame interval {frame_interval:?} plus measured queue delay {:?}",
            reading.queued
        );
    }

    fn manual_budget(
        cap: u64,
        window: Duration,
        now: &std::sync::Arc<std::sync::Mutex<std::time::Instant>>,
    ) -> std::sync::Arc<PlaybackBudget> {
        let clock_now = std::sync::Arc::clone(now);
        std::sync::Arc::new(
            PlaybackBudget::with_clock(
                PlaybackBudgetConfig {
                    cap,
                    window,
                    open_cost: 1,
                    seek_cost: 1,
                },
                move || *clock_now.lock().expect("test clock lock"),
            )
            .expect("valid test budget"),
        )
    }

    fn widget_player_for_test(
        budget: Arc<PlaybackBudget>,
        commands: std::sync::mpsc::Sender<VideoWorkerCommand>,
        events: std::sync::mpsc::Receiver<VideoWorkerEvent>,
        frames: LatestFrameMailbox,
    ) -> WidgetVideoPlayer {
        WidgetVideoPlayer {
            budget,
            commands,
            pending_commands: std::collections::VecDeque::new(),
            retry_after: None,
            foreground_retry: None,
            freeze_sent: false,
            events,
            frames,
            state: PlaybackState::Stopped,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            pending_error: None,
            pending_event: None,
            generation: 0,
            last_transport_sequence: 0,
            last_frame_sequence: 0,
            pending_transport_acks: 0,
            worker_disconnected_reported: false,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn disconnected_widget_player_for_test() -> WidgetVideoPlayer {
        let (commands, command_receiver) = std::sync::mpsc::channel();
        drop(command_receiver);
        let (event_sender, events) = std::sync::mpsc::channel();
        drop(event_sender);
        widget_player_for_test(
            default_test_budget(),
            commands,
            events,
            LatestFrameMailbox::default(),
        )
    }

    #[cfg(feature = "video")]
    fn admitted_command(budget: &PlaybackBudget, command: VideoCommand) -> VideoWorkerCommand {
        let permit = budget
            .admit(command.work())
            .expect("test command admission");
        VideoWorkerCommand::Work(AdmittedVideoCommand { command, permit })
    }

    #[cfg(feature = "video")]
    fn receive_admitted(
        commands: &std::sync::mpsc::Receiver<VideoWorkerCommand>,
    ) -> AdmittedVideoCommand {
        loop {
            match commands.try_recv().expect("admitted command") {
                VideoWorkerCommand::Work(command) => return command,
                VideoWorkerCommand::BudgetSuspend | VideoWorkerCommand::Suspend { .. } => {}
                VideoWorkerCommand::Shutdown => panic!("unexpected shutdown"),
            }
        }
    }

    #[test]
    fn budget_refills_on_the_shared_clock() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(2, Duration::from_millis(10), &now);

        assert!(budget.charge(PlaybackWork::Command).is_ok());
        assert!(budget.charge(PlaybackWork::FrameScale).is_ok());
        assert_eq!(
            budget.charge(PlaybackWork::PacketRead),
            Err(PlaybackBudgetError::Exhausted {
                retry_after: Duration::from_millis(10),
            })
        );

        *now.lock().expect("test clock lock") = start + Duration::from_millis(4);
        assert_eq!(
            budget.charge(PlaybackWork::PacketRead),
            Err(PlaybackBudgetError::Exhausted {
                retry_after: Duration::from_millis(6),
            })
        );

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        assert!(budget.charge(PlaybackWork::PacketRead).is_ok());
    }

    #[test]
    fn audio_and_video_charges_share_one_allowance() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(2, Duration::from_millis(10), &now);

        assert!(budget.charge(PlaybackWork::AudioResample).is_ok());
        assert!(budget.charge(PlaybackWork::FrameScale).is_ok());
        assert!(budget.charge(PlaybackWork::PacketRead).is_err());

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        assert!(budget.charge(PlaybackWork::PacketRead).is_ok());
    }

    #[test]
    fn budget_charges_exact_configured_costs() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let clock_now = Arc::clone(&now);
        let budget = PlaybackBudget::with_clock(
            PlaybackBudgetConfig {
                cap: 10,
                window: Duration::from_millis(10),
                open_cost: 4,
                seek_cost: 3,
            },
            move || *clock_now.lock().expect("test clock lock"),
        )
        .expect("valid budget");

        budget.charge(PlaybackWork::Open).expect("open charge");
        assert_eq!(budget.state.lock().remaining, 6);
        budget.charge(PlaybackWork::Seek).expect("seek charge");
        assert_eq!(budget.state.lock().remaining, 3);
        budget
            .charge(PlaybackWork::Command)
            .expect("command charge");
        budget
            .charge(PlaybackWork::AudioResample)
            .expect("audio charge");
        budget
            .charge(PlaybackWork::FrameCopy)
            .expect("video charge");
        assert_eq!(budget.state.lock().remaining, 0);
        assert_eq!(
            budget.charge(PlaybackWork::PacketRead),
            Err(PlaybackBudgetError::Exhausted {
                retry_after: Duration::from_millis(10),
            })
        );
    }

    #[test]
    fn budget_rejects_invalid_config() {
        let invalid = PlaybackBudgetConfig {
            cap: 0,
            window: Duration::from_millis(10),
            open_cost: 1,
            seek_cost: 1,
        };
        assert!(matches!(
            PlaybackBudget::new(invalid),
            Err(PlaybackBudgetError::InvalidConfig)
        ));

        let invalid = PlaybackBudgetConfig {
            cap: 1,
            window: Duration::ZERO,
            open_cost: 1,
            seek_cost: 1,
        };
        assert!(matches!(
            PlaybackBudget::new(invalid),
            Err(PlaybackBudgetError::InvalidConfig)
        ));

        let invalid = PlaybackBudgetConfig {
            cap: 1,
            window: Duration::from_millis(10),
            open_cost: 2,
            seek_cost: 1,
        };
        assert!(matches!(
            PlaybackBudget::new(invalid),
            Err(PlaybackBudgetError::InvalidConfig)
        ));

        let invalid = PlaybackBudgetConfig {
            cap: 1,
            window: Duration::from_millis(10),
            open_cost: 0,
            seek_cost: 1,
        };
        assert!(matches!(
            PlaybackBudget::new(invalid),
            Err(PlaybackBudgetError::InvalidConfig)
        ));

        let invalid = PlaybackBudgetConfig {
            cap: 1,
            window: Duration::from_millis(10),
            open_cost: 1,
            seek_cost: 0,
        };
        assert!(matches!(
            PlaybackBudget::new(invalid),
            Err(PlaybackBudgetError::InvalidConfig)
        ));
    }

    #[cfg(feature = "video")]
    #[test]
    fn replacement_opens_preserve_the_widget_allowance() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(3, Duration::from_millis(10), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );

        frames.invalidate(1);
        assert_eq!(
            worker.enqueue_command(admitted_command(
                &budget,
                VideoCommand::OpenLocal {
                    path: nonzero_pts_fixture(),
                    generation: 1,
                },
            )),
            WorkerControl::Continue
        );
        frames.invalidate(2);
        assert_eq!(
            worker.enqueue_command(admitted_command(
                &budget,
                VideoCommand::OpenLocal {
                    path: nonzero_pts_fixture(),
                    generation: 2,
                },
            )),
            WorkerControl::Continue
        );
        assert!(Arc::ptr_eq(&worker.player.budget, &budget));
        assert_eq!(budget.state.lock().remaining, 1);

        worker.player.state = PlaybackState::Playing;
        worker
            .player
            .timeline
            .rebase(Duration::from_millis(100), start, true);
        worker.advance();
        assert_eq!(
            budget.state.lock().remaining,
            0,
            "the replacement player must spend the original widget allowance"
        );
        assert_eq!(
            worker.tick_retry_at,
            Some(start + Duration::from_millis(10))
        );
        assert_eq!(events.try_recv().expect("first open").sequence(), 1);
        assert_eq!(events.try_recv().expect("replacement open").sequence(), 2);
        assert!(events.try_recv().is_err());

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        worker.advance();
        assert_eq!(budget.state.lock().remaining, 0);
        assert_eq!(
            worker.tick_retry_at,
            Some(start + Duration::from_millis(20))
        );
    }

    #[test]
    fn delivery_backpressure_waits_for_consumer_without_reordering() {
        let frame = |pts_ms| DecodedFrame {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
            presentation_time: Duration::from_millis(pts_ms),
        };
        let snapshot = VideoSnapshot {
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::from_secs(1),
        };
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(10, Duration::from_secs(60), &now);
        let (event_sender, _events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        frames.set_delivery_backpressure(true);
        frames.publish(Some(frame(100)), snapshot, 1, 1);
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        worker.generation = 1;
        worker.sequence = 1;
        worker.pending_publications.push_back(PendingPublication {
            frame: Some(frame(200)),
            snapshot,
        });

        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert_eq!(worker.sequence, 1);
        assert_eq!(worker.pending_publications.len(), 1);
        assert!(worker.tick_retry_at.is_some());
        assert_eq!(budget.state.lock().remaining, 10);
        assert_eq!(frames.stats().published_frames, 1);

        let first = frames.take().expect("first frame is consumed");
        let first = first.frame.expect("first frame payload");
        assert_eq!(first.presentation_time, Duration::from_millis(100));
        frames.record_consumed(&first);

        *now.lock().expect("test clock lock") = start + DECODE_POLL_INTERVAL;
        assert_eq!(worker.retry(), WorkerControl::Continue);
        assert_eq!(worker.sequence, 2);
        assert!(worker.pending_publications.is_empty());
        let stats = frames.stats();
        assert_eq!(stats.published_frames, 2);
        assert_eq!(stats.replaced_frames, 0);
        let second = frames.take().expect("second frame is published");
        assert_eq!(
            second
                .frame
                .expect("second frame payload")
                .presentation_time,
            Duration::from_millis(200)
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn pause_waits_for_older_backpressured_publication() {
        let frame = |pts_ms| DecodedFrame {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
            presentation_time: Duration::from_millis(pts_ms),
        };
        let snapshot = VideoSnapshot {
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::from_secs(1),
        };
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(10, Duration::from_millis(10), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        frames.set_delivery_backpressure(true);
        frames.publish(Some(frame(100)), snapshot, 1, 1);
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        worker.generation = 1;
        worker.sequence = 1;
        worker.player.state = PlaybackState::Playing;
        worker.pending_publications.push_back(PendingPublication {
            frame: Some(frame(200)),
            snapshot,
        });

        assert_eq!(
            worker.enqueue_command(admitted_command(&budget, VideoCommand::Pause)),
            WorkerControl::Continue
        );
        assert_eq!(worker.player.state(), PlaybackState::Playing);
        assert_eq!(worker.pending_commands.len(), 1);
        assert!(worker.tick_retry_at.is_some());

        let first = frames.take().expect("first frame is consumed");
        frames.record_consumed(&first.frame.expect("first frame payload"));
        *now.lock().expect("test clock lock") = start + DECODE_POLL_INTERVAL;
        assert_eq!(worker.retry(), WorkerControl::Continue);

        assert_eq!(worker.sequence, 3);
        assert_eq!(worker.player.state(), PlaybackState::Paused);
        assert!(worker.pending_commands.is_empty());
        let second = frames.take().expect("older publication precedes pause");
        assert_eq!(
            second
                .frame
                .expect("second frame payload")
                .presentation_time,
            Duration::from_millis(200)
        );
        assert!(matches!(
            events.try_recv().expect("pause acknowledgement"),
            VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 3,
                snapshot,
            } if snapshot.state == PlaybackState::Paused
        ));
    }

    #[test]
    fn pause_acknowledgement_preserves_older_frame_and_final_state() {
        let snapshot = VideoSnapshot {
            state: PlaybackState::Playing,
            position: Duration::from_millis(100),
            duration: Duration::from_secs(1),
        };
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(100, Duration::from_secs(60), &now);
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut widget =
            widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::clone(&widget.cancel),
        );
        frames.invalidate(1);
        frames.set_delivery_backpressure(true);
        widget.generation = 1;
        widget.state = PlaybackState::Playing;
        widget.duration = Duration::from_secs(1);
        worker.generation = 1;
        worker.player.state = PlaybackState::Playing;
        worker.player.duration = Duration::from_secs(1);
        worker.player.timeline.rebase(Duration::ZERO, start, true);
        worker.pending_publications.push_back(PendingPublication {
            frame: Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::from_millis(100),
            }),
            snapshot,
        });

        assert!(widget.pause());
        let work = command_receiver.try_recv().expect("pause command");
        assert_eq!(worker.enqueue_command(work), WorkerControl::Continue);
        assert_eq!(worker.player.state(), PlaybackState::Paused);

        let poll = widget.poll();
        assert!(
            poll.frame.is_some(),
            "the older frame is still delivered before the acknowledgement"
        );
        assert_eq!(
            widget.state,
            PlaybackState::Paused,
            "the foreground converges to the acknowledged pause"
        );
    }

    #[test]
    fn play_acknowledgement_restores_state_after_queued_completion() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(100, Duration::from_secs(60), &now);
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut widget =
            widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::clone(&widget.cancel),
        );
        frames.invalidate(1);
        widget.generation = 1;
        widget.state = PlaybackState::Playing;
        widget.duration = Duration::from_secs(1);
        worker.generation = 1;
        worker.player.state = PlaybackState::Finished;
        worker.player.duration = Duration::from_secs(1);
        worker
            .player
            .timeline
            .rebase(Duration::from_secs(1), start, false);

        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert!(widget.play());
        let work = command_receiver.try_recv().expect("play command");
        assert_eq!(worker.enqueue_command(work), WorkerControl::Continue);
        assert_eq!(worker.player.state(), PlaybackState::Playing);

        let _ = widget.poll();
        let _ = widget.poll();
        assert_eq!(
            widget.state,
            PlaybackState::Playing,
            "a queued completion cannot re-terminate the acknowledged restart"
        );
    }

    #[test]
    fn acknowledgement_does_not_suppress_older_frame_payload() {
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        let mut widget =
            widget_player_for_test(default_test_budget(), commands, events, frames.clone());
        widget.generation = 1;
        widget.state = PlaybackState::Playing;
        widget.duration = Duration::from_secs(1);
        let paused = VideoSnapshot {
            state: PlaybackState::Paused,
            position: Duration::from_millis(100),
            duration: Duration::from_secs(1),
        };

        event_sender
            .send(VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 2,
                snapshot: paused,
            })
            .expect("queue newer acknowledgement");
        let _ = widget.poll();

        // Model the worker publishing between the mailbox check and event drain.
        frames.publish(
            Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::from_millis(100),
            }),
            VideoSnapshot {
                state: PlaybackState::Playing,
                position: Duration::from_millis(100),
                duration: Duration::from_secs(1),
            },
            1,
            1,
        );
        let poll = widget.poll();
        assert!(
            poll.frame.is_some(),
            "a newer acknowledgement cannot discard the older frame payload"
        );
        assert_eq!(
            widget.state,
            PlaybackState::Paused,
            "payload delivery does not reapply the older transport snapshot"
        );
    }

    #[test]
    fn pause_keeps_pending_work_until_acknowledgement_drains() {
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        let mut widget = widget_player_for_test(default_test_budget(), commands, events, frames);
        widget.generation = 1;
        widget.state = PlaybackState::Playing;

        assert!(widget.pause());
        assert!(
            widget.has_pending_commands(),
            "a sent Pause remains pending until its acknowledgement drains"
        );

        event_sender
            .send(VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 1,
                snapshot: VideoSnapshot {
                    state: PlaybackState::Paused,
                    position: Duration::ZERO,
                    duration: Duration::from_secs(1),
                },
            })
            .expect("queue pause acknowledgement");
        let _ = widget.poll();
        assert!(
            !widget.has_pending_commands(),
            "a drained acknowledgement returns the paused player to idle"
        );
    }

    #[test]
    fn failed_event_does_not_clear_newer_transport_acknowledgement() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, &now);
        budget
            .charge(PlaybackWork::Command)
            .expect("spend allowance");
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        let mut widget = widget_player_for_test(budget, commands, events, frames);
        widget.generation = 1;
        event_sender
            .send(VideoWorkerEvent::Failed {
                generation: 1,
                sequence: 1,
                error: "older failure".to_string(),
            })
            .expect("queue older failure");

        let first = widget.poll();
        assert_eq!(first.retry_after, Some(window));
        *now.lock().expect("test clock lock") = start + window;
        assert!(widget.play());

        *now.lock().expect("test clock lock") = start + window + window;
        let failed = widget.poll();
        assert!(failed.error().is_some());
        assert!(
            widget.has_pending_commands(),
            "an older failure cannot erase a newer Play's pending acknowledgement"
        );

        event_sender
            .send(VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 2,
                snapshot: VideoSnapshot {
                    state: PlaybackState::Playing,
                    position: Duration::ZERO,
                    duration: Duration::from_secs(1),
                },
            })
            .expect("queue newer Play acknowledgement");
        *now.lock().expect("test clock lock") = start + window + window + window;
        let _ = widget.poll();
        assert_eq!(widget.state, PlaybackState::Playing);
        assert!(!widget.has_pending_commands());
    }

    #[test]
    fn failed_transport_command_drains_its_acknowledgement() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(100, Duration::from_secs(60), &now);
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut widget =
            widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::clone(&widget.cancel),
        );
        frames.invalidate(1);
        widget.generation = 1;
        widget.state = PlaybackState::Paused;
        widget.duration = Duration::from_secs(1);
        worker.generation = 1;
        worker.player.state = PlaybackState::Paused;
        worker.player.duration = Duration::from_secs(1);
        worker.player.timeline.rebase(Duration::ZERO, start, false);

        assert!(widget.play());
        let work = command_receiver.try_recv().expect("Play command");
        let VideoWorkerCommand::Work(AdmittedVideoCommand { command, .. }) = work else {
            panic!("expected admitted Play");
        };
        let wrong_work = budget.admit(PlaybackWork::Open).expect("wrong-work permit");
        assert_eq!(
            worker.enqueue_command(VideoWorkerCommand::Work(AdmittedVideoCommand {
                command,
                permit: wrong_work,
            })),
            WorkerControl::Continue
        );

        let poll = widget.poll();
        assert!(poll.error().is_some());
        assert_eq!(widget.pending_transport_acks, 0);
        assert!(!widget.has_pending_commands());
    }

    #[test]
    fn idle_decode_does_not_charge_or_publish_a_snapshot() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let (event_sender, _events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        worker.player.state = PlaybackState::Playing;

        assert_eq!(worker.advance(), WorkerControl::Continue);

        assert_eq!(budget.state.lock().remaining, 1);
        assert!(worker.pending_publications.is_empty());
        assert!(!frames.has_update());
    }

    #[test]
    fn finished_backpressure_preserves_final_frame_and_completes_once() {
        let frame = DecodedFrame {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
            presentation_time: Duration::from_millis(900),
        };
        let snapshot = VideoSnapshot {
            state: PlaybackState::Playing,
            position: Duration::from_millis(900),
            duration: Duration::from_secs(1),
        };
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(10, Duration::from_secs(60), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        frames.set_delivery_backpressure(true);
        frames.publish(Some(frame), snapshot, 1, 1);
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        worker.generation = 1;
        worker.sequence = 1;
        worker.player.state = PlaybackState::Finished;
        worker.player.duration = Duration::from_secs(1);
        worker
            .player
            .timeline
            .rebase(Duration::from_secs(1), start, false);

        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert!(
            events.try_recv().is_err(),
            "Completed overtook or repeated before final-frame consumption"
        );

        let final_frame = frames
            .take()
            .expect("final frame remains available")
            .frame
            .expect("final frame payload");
        assert_eq!(
            final_frame.presentation_time,
            Duration::from_millis(900),
            "terminal publication preserves the final frame"
        );

        *now.lock().expect("test clock lock") = start + DECODE_POLL_INTERVAL;
        assert_eq!(worker.retry(), WorkerControl::Continue);
        assert!(matches!(
            events.try_recv().expect("one terminal event"),
            VideoWorkerEvent::Completed { generation: 1, .. }
        ));

        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert!(
            events.try_recv().is_err(),
            "Completed repeats after its generation finished"
        );
    }

    #[test]
    fn restart_rearms_completed_publication() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(10, Duration::from_secs(60), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames,
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        worker.generation = 1;
        worker.player.state = PlaybackState::Finished;
        worker.player.duration = Duration::from_secs(1);
        worker
            .player
            .timeline
            .rebase(Duration::from_secs(1), start, false);

        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert!(matches!(
            events.try_recv().expect("initial terminal event"),
            VideoWorkerEvent::Completed { generation: 1, .. }
        ));

        let permit = budget.admit(PlaybackWork::Seek).expect("restart admission");
        assert_eq!(
            worker.enqueue_command(VideoWorkerCommand::Work(AdmittedVideoCommand {
                command: VideoCommand::Restart,
                permit,
            })),
            WorkerControl::Continue
        );
        assert_eq!(worker.player.state(), PlaybackState::Playing);
        assert!(matches!(
            events.try_recv().expect("restart acknowledgement"),
            VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 2,
                snapshot,
            } if snapshot.state == PlaybackState::Playing
        ));

        worker.player.state = PlaybackState::Finished;
        worker
            .player
            .timeline
            .rebase(Duration::from_secs(1), start, false);
        assert_eq!(worker.advance(), WorkerControl::Continue);
        assert!(matches!(
            events
                .try_recv()
                .expect("restart rearms terminal publication"),
            VideoWorkerEvent::Completed {
                generation: 1,
                sequence: 3,
                ..
            }
        ));
    }

    #[cfg(feature = "video")]
    #[test]
    fn publication_retry_preserves_the_frame_without_duplicates() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        frames.invalidate(1);
        worker.enqueue_command(admitted_command(
            &budget,
            VideoCommand::OpenLocal {
                path: nonzero_pts_fixture(),
                generation: 1,
            },
        ));
        frames.take().expect("poster frame");
        events.try_recv().expect("initial open");
        worker.player.state = PlaybackState::Playing;
        worker.player.timeline.rebase(Duration::ZERO, start, true);

        let mut pending_at = None;
        for step in 1..=128 {
            let current = start + Duration::from_millis(10 * step);
            *now.lock().expect("test clock lock") = current;
            worker.advance();
            if worker
                .pending_publications
                .front()
                .is_some_and(|publication| publication.frame.is_some())
            {
                pending_at = Some(current);
                break;
            }
            drop(frames.take());
        }
        let current = pending_at.expect("a decoded frame reaches the publication boundary");
        assert_eq!(worker.pending_publications.len(), 1);
        assert_eq!(
            worker.tick_retry_at,
            Some(current + Duration::from_millis(10))
        );
        assert!(frames.take().is_none(), "exhaustion publishes nothing");
        let expected_pts = worker.pending_publications[0]
            .frame
            .as_ref()
            .expect("pending frame")
            .presentation_time;
        let expected_sequence = worker.sequence + 1;

        *now.lock().expect("test clock lock") = current + Duration::from_millis(10);
        worker.advance();
        assert!(worker.pending_publications.is_empty());
        assert_eq!(worker.sequence, expected_sequence);
        let update = frames.take().expect("frame publishes after refill");
        assert_eq!(
            update.frame.expect("published frame").presentation_time,
            expected_pts
        );

        worker.publish_oldest();
        assert_eq!(worker.sequence, expected_sequence);
        assert!(
            frames.take().is_none(),
            "an empty retry cannot republish the frame"
        );
        assert!(events.try_recv().is_err());
    }

    #[cfg(feature = "video")]
    #[test]
    fn exhausted_open_and_seek_resume_in_command_order() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        budget
            .charge(PlaybackWork::Command)
            .expect("spend allowance");
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (_event_sender, events) = std::sync::mpsc::channel();
        let mut player =
            widget_player_for_test(budget, commands, events, LatestFrameMailbox::default());

        player.open(&playback_fixture());
        player.seek(Duration::from_millis(500));
        assert_eq!(player.pending_commands.len(), 2);
        assert_eq!(player.retry_after, Some(Duration::from_millis(10)));
        match command_receiver.try_recv() {
            Ok(VideoWorkerCommand::BudgetSuspend) => {}
            Ok(VideoWorkerCommand::Work(_)) => {
                panic!("open was admitted without remaining allowance")
            }
            Ok(VideoWorkerCommand::Suspend { .. }) => {
                panic!("unexpected lifecycle suspension")
            }
            Ok(VideoWorkerCommand::Shutdown) => panic!("unexpected shutdown"),
            Err(error) => panic!("missing suspension message: {error}"),
        }

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        player.flush_commands();
        assert_eq!(player.pending_commands.len(), 1);
        assert_eq!(player.retry_after, Some(Duration::from_millis(10)));
        let open = receive_admitted(&command_receiver);
        assert!(matches!(
            open.command,
            VideoCommand::OpenLocal { generation: 1, .. }
        ));

        *now.lock().expect("test clock lock") = start + Duration::from_millis(20);
        player.flush_commands();
        assert!(player.pending_commands.is_empty());
        assert_eq!(player.retry_after, None);
        let seek = receive_admitted(&command_receiver);
        assert!(matches!(
            seek.command,
            VideoCommand::Seek {
                position,
                generation: 2,
            } if position == Duration::from_millis(500)
        ));
        assert!(
            command_receiver.try_recv().is_err(),
            "retry submits no duplicate commands"
        );
    }

    #[test]
    fn budget_suspend_does_not_cancel_ffmpeg_io() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let (command_sender, command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker_budget = Arc::clone(&budget);
        let worker = std::thread::spawn(move || {
            run_video_worker(
                command_receiver,
                event_sender,
                LatestFrameMailbox::default(),
                worker_cancel,
                worker_budget,
            );
        });

        command_sender
            .send(VideoWorkerCommand::BudgetSuspend)
            .expect("budget suspension reaches the worker");
        command_sender
            .send(VideoWorkerCommand::Shutdown)
            .expect("shutdown reaches the worker");
        worker.join().expect("worker stops cleanly");

        assert!(
            !cancel.load(Ordering::Relaxed),
            "cooperative budget freezing must not interrupt FFmpeg I/O"
        );
        assert!(
            events.try_recv().is_err(),
            "budget suspension is not a playback failure"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn finished_play_retries_seek_upgrade_without_failure() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let clock_now = Arc::clone(&now);
        let budget = Arc::new(
            PlaybackBudget::with_clock(
                PlaybackBudgetConfig {
                    cap: 3,
                    window,
                    open_cost: 1,
                    seek_cost: 2,
                },
                move || *clock_now.lock().expect("test clock lock"),
            )
            .expect("valid restart-retry budget"),
        );
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        frames.invalidate(1);
        worker.enqueue_command(admitted_command(
            &budget,
            VideoCommand::OpenLocal {
                path: opus_fixture(),
                generation: 1,
            },
        ));
        events.try_recv().expect("initial open");
        worker.player.state = PlaybackState::Finished;
        let permit = budget
            .admit(PlaybackWork::Command)
            .expect("admit generic play");

        worker.enqueue_command(VideoWorkerCommand::Work(AdmittedVideoCommand {
            command: VideoCommand::Play,
            permit,
        }));
        assert_eq!(worker.pending_commands.len(), 1);
        assert_eq!(worker.tick_retry_at, Some(start + window));
        assert!(
            events.try_recv().is_err(),
            "exhaustion is not playback failure"
        );

        *now.lock().expect("test clock lock") = start + window;
        worker.retry();
        assert!(worker.pending_commands.is_empty());
        assert_eq!(worker.player.state, PlaybackState::Playing);
        assert!(matches!(
            events.try_recv().expect("retry acknowledgement"),
            VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 2,
                snapshot,
            } if snapshot.state == PlaybackState::Playing
        ));
        assert!(
            events.try_recv().is_err(),
            "retry emits no duplicate failure"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn queue_full_rejection_preserves_generation_and_drains_prior_commands() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, &now);
        budget
            .charge(PlaybackWork::Command)
            .expect("spend allowance");
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (_event_sender, events) = std::sync::mpsc::channel();
        let mut player = widget_player_for_test(
            Arc::clone(&budget),
            commands,
            events,
            LatestFrameMailbox::default(),
        );
        for _ in 0..COMMAND_QUEUE_LIMIT {
            player.set_speed(1.0);
        }
        let generation = player.generation;
        player.seek(Duration::from_millis(500));

        assert_eq!(player.generation, generation);
        assert_eq!(player.position(), Duration::ZERO);
        assert_eq!(player.pending_commands.len(), COMMAND_QUEUE_LIMIT);
        assert!(
            player
                .pending_error
                .as_deref()
                .is_some_and(|error| error.contains("queue full"))
        );
        assert!(player.has_pending_commands());
        assert!(!player.cancel.load(Ordering::Relaxed));
        assert!(!player.set_speed(2.0), "queue-full rate change is rejected");
        player.state = PlaybackState::Playing;
        player.pause();
        assert_eq!(player.state, PlaybackState::Playing);
        player.state = PlaybackState::Paused;
        player.play();
        assert_eq!(player.state, PlaybackState::Paused);

        for step in 1..=COMMAND_QUEUE_LIMIT {
            *now.lock().expect("test clock lock") = start + window * step as u32;
            player.flush_commands();
            let command = receive_admitted(&command_receiver);
            assert!(matches!(command.command, VideoCommand::SetSpeed { .. }));
            assert_eq!(player.pending_commands.len(), COMMAND_QUEUE_LIMIT - step);
        }
        assert_eq!(player.generation, generation);
        assert!(command_receiver.try_recv().is_err());
    }

    #[cfg(feature = "video")]
    #[test]
    fn foreground_retry_remains_pending_across_pause() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, &now);
        budget
            .charge(PlaybackWork::Command)
            .expect("spend allowance");
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let mut player =
            widget_player_for_test(budget, commands, events, LatestFrameMailbox::default());
        player.generation = 1;
        event_sender
            .send(VideoWorkerEvent::Completed {
                generation: 1,
                sequence: 1,
                snapshot: VideoSnapshot {
                    state: PlaybackState::Finished,
                    position: Duration::from_secs(1),
                    duration: Duration::from_secs(1),
                },
            })
            .expect("queue completion");

        assert!(
            player.has_pending_commands(),
            "channel backlog is visible before the first poll"
        );
        assert!(
            player.pending_event.is_some(),
            "inspection preserves the event"
        );
        let first = player.poll();
        assert_eq!(first.retry_after, Some(window));
        assert!(player.pending_commands.is_empty());
        assert!(player.retry_after.is_none());
        assert!(player.has_pending_commands());

        *now.lock().expect("test clock lock") = start + window;
        player.pause();
        assert!(
            player.has_pending_commands(),
            "Pause cannot strand the event"
        );
        *now.lock().expect("test clock lock") = start + window + window;
        let resumed = player.poll();
        assert!(resumed.has_completed());

        *now.lock().expect("test clock lock") = start + window + window + window;
        event_sender
            .send(VideoWorkerEvent::TransportState {
                generation: 1,
                sequence: 2,
                snapshot: VideoSnapshot {
                    state: PlaybackState::Paused,
                    position: Duration::from_secs(1),
                    duration: Duration::from_secs(1),
                },
            })
            .expect("queue pause acknowledgement");
        let _ = player.poll();
        assert!(!player.has_pending_commands());
    }

    #[cfg(feature = "video")]
    #[test]
    fn reset_commands_refuse_wrong_permit_then_resume_in_order() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let clock_now = Arc::clone(&now);
        let budget = Arc::new(
            PlaybackBudget::with_clock(
                PlaybackBudgetConfig {
                    cap: 3,
                    window,
                    open_cost: 1,
                    seek_cost: 2,
                },
                move || *clock_now.lock().expect("test clock lock"),
            )
            .expect("valid reset-test budget"),
        );
        let player_now = Arc::clone(&now);
        let mut player = VideoPlayer::with_clocks(Arc::clone(&budget), move || {
            *player_now.lock().expect("test clock lock")
        });
        player.open(&opus_fixture()).expect("open fixture");
        player.state = PlaybackState::Finished;
        let generation = player
            .audio_reading()
            .expect("initial audio generation")
            .generation;

        let command = budget
            .admit(PlaybackWork::Open)
            .expect("admit wrong-type command");
        assert!(player.play_with_permit(&command).is_err());
        assert_eq!(player.state, PlaybackState::Finished);
        assert_eq!(
            player
                .audio_reading()
                .expect("generation after refused restart")
                .generation,
            generation,
            "wrong-type restart permit did no reset work"
        );

        *now.lock().expect("test clock lock") = start + window;
        let seek = budget.admit(PlaybackWork::Seek).expect("admit restart");
        player.play_with_permit(&seek).expect("admitted restart");
        assert_eq!(player.state, PlaybackState::Playing);
        let generation = player
            .audio_reading()
            .expect("generation after restart")
            .generation;

        let command = budget
            .admit(PlaybackWork::Command)
            .expect("admit generic stop command");
        assert!(player.stop_with_permit(&command).is_err());
        assert_eq!(player.state, PlaybackState::Playing);
        assert_eq!(
            player
                .audio_reading()
                .expect("generation after refused stop")
                .generation,
            generation,
            "wrong-type stop permit did no reset work"
        );

        *now.lock().expect("test clock lock") = start + window + window;
        let seek = budget.admit(PlaybackWork::Seek).expect("admit stop");
        player.stop_with_permit(&seek).expect("admitted stop");
        assert_eq!(player.state, PlaybackState::Stopped);
    }

    #[cfg(feature = "video")]
    #[test]
    fn operator_suspend_fences_old_generation_and_allows_new_work() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1_000, Duration::from_secs(60), &now);
        let (commands, command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut widget =
            widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
        let (worker_event_sender, _worker_events) = std::sync::mpsc::channel();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            worker_event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        let snapshot = VideoSnapshot {
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::from_secs(1),
        };
        widget.generation = 1;
        widget.state = PlaybackState::Playing;
        worker.generation = 1;
        worker.player.state = PlaybackState::Playing;
        frames.invalidate(1);
        frames.publish(
            Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::ZERO,
            }),
            snapshot,
            1,
            1,
        );
        let old_event = VideoWorkerEvent::Opened {
            generation: 1,
            sequence: 1,
            snapshot,
        };
        event_sender.send(old_event).expect("queue old event");
        widget.pending_event = Some(VideoWorkerEvent::Opened {
            generation: 1,
            sequence: 1,
            snapshot,
        });
        let VideoWorkerCommand::Work(pending) = admitted_command(&budget, VideoCommand::Play)
        else {
            panic!("expected admitted work");
        };
        worker.pending_commands.push_back(pending);
        worker.pending_publications.push_back(PendingPublication {
            frame: None,
            snapshot,
        });

        widget.suspend();
        assert_eq!(widget.generation, 2);
        assert!(!widget.is_playing());
        assert!(!frames.has_update());
        assert!(widget.pending_event.is_none());
        match command_receiver.try_recv() {
            Ok(VideoWorkerCommand::Suspend { generation }) => assert_eq!(generation, 2),
            _ => panic!("unexpected suspend message"),
        }
        worker.enqueue_command(VideoWorkerCommand::Suspend { generation: 2 });
        assert_eq!(worker.generation, 2);
        assert!(worker.pending_commands.is_empty());
        assert!(worker.pending_publications.is_empty());
        assert_eq!(worker.player.state, PlaybackState::Paused);

        let poll = widget.poll();
        assert!(!widget.is_playing());
        assert!(poll.frame.is_none());
        assert!(poll.events.is_empty(), "old-generation events stay fenced");

        widget.play();
        let work = command_receiver.try_recv().expect("new-generation play");
        worker.enqueue_command(work);
        worker.advance();
        let _ = widget.poll();
        assert!(widget.is_playing(), "new-generation work remains eligible");
    }

    #[cfg(feature = "video")]
    #[test]
    fn worker_retry_remains_responsive_to_transport_and_shutdown() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let (event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let mut worker = VideoWorker::new(
            Arc::clone(&budget),
            frames.clone(),
            event_sender,
            Arc::new(AtomicBool::new(false)),
        );
        frames.invalidate(1);
        worker.enqueue_command(admitted_command(
            &budget,
            VideoCommand::OpenLocal {
                path: nonzero_pts_fixture(),
                generation: 1,
            },
        ));
        assert_eq!(budget.state.lock().remaining, 0);
        events.try_recv().expect("initial open");
        worker.player.state = PlaybackState::Playing;
        worker
            .player
            .timeline
            .rebase(Duration::from_millis(100), start, true);
        worker.advance();
        assert_eq!(
            worker.tick_retry_at,
            Some(start + Duration::from_millis(10))
        );

        assert_eq!(
            worker.enqueue_command(VideoWorkerCommand::Suspend { generation: 2 }),
            WorkerControl::Continue
        );
        assert_eq!(worker.player.state, PlaybackState::Paused);
        assert!(worker.tick_retry_at.is_none());

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        frames.invalidate(2);
        worker.enqueue_command(admitted_command(
            &budget,
            VideoCommand::Seek {
                position: Duration::from_millis(500),
                generation: 2,
            },
        ));
        assert_eq!(worker.player.position(), Duration::from_millis(500));

        *now.lock().expect("test clock lock") = start + Duration::from_millis(20);
        frames.invalidate(3);
        worker.enqueue_command(admitted_command(
            &budget,
            VideoCommand::Stop { generation: 3 },
        ));
        assert_eq!(worker.player.state, PlaybackState::Stopped);
        assert!(worker.pending_commands.is_empty());

        assert_eq!(
            worker.enqueue_command(VideoWorkerCommand::Shutdown),
            WorkerControl::Shutdown,
            "shutdown interrupts retry without waiting for another refill"
        );
        assert_eq!(budget.state.lock().remaining, 0);
        assert!(
            events.try_recv().is_ok(),
            "only the seek publishes an event"
        );
        assert!(events.try_recv().is_err());
    }

    #[cfg(feature = "video")]
    #[test]
    fn video_decode_retry_preserves_the_due_frame() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let mut decoder = ffmpeg_impl::VideoDecoderInner::open(
            &nonzero_pts_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("video-only fixture opens");
        let permit = budget.admit(PlaybackWork::Open).expect("poster admission");
        let first = decoder
            .decode_frame_at(Duration::ZERO, PlaybackAuthorization::Admitted(&permit))
            .expect("admitted poster decode");
        assert!(matches!(first, DecodeOutcome::Frame(_)));

        let mut delivered = None;
        let mut retries = 0;
        for step in 1..=64 {
            *now.lock().expect("test clock lock") = start + Duration::from_millis(10 * step);

            match decoder
                .decode_frame_at(
                    Duration::from_millis(100),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("budget retry is not a decode failure")
            {
                DecodeOutcome::RetryAfter(delay) => {
                    retries += 1;
                    assert_eq!(delay, Duration::from_millis(10));
                }
                DecodeOutcome::Frame(frame) => {
                    delivered = Some(frame);
                    break;
                }
                DecodeOutcome::Pending | DecodeOutcome::EndOfStream => {
                    panic!("the due 100ms frame was lost at a retry boundary")
                }
            }
        }
        assert!(retries > 0, "the tiny allowance forces video inner retries");
        assert_eq!(
            delivered
                .expect("decode resumes after refill")
                .presentation_time,
            Duration::from_millis(100)
        );

        *now.lock().expect("test clock lock") = start + Duration::from_millis(650);
        assert!(
            matches!(
                decoder
                    .decode_frame_at(
                        Duration::from_millis(100),
                        PlaybackAuthorization::Metered(budget.as_ref()),
                    )
                    .expect("repeat observation"),
                DecodeOutcome::Pending
            ),
            "the delivered frame is not emitted a second time"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn eof_drains_ready_frames_before_finishing() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1_000_000, Duration::from_secs(60), &now);
        let player_now = Arc::clone(&now);
        let mut player = VideoPlayer::with_clocks(Arc::clone(&budget), move || {
            *player_now.lock().expect("test clock lock")
        });
        let mut decoder = ffmpeg_impl::VideoDecoderInner::open(
            &nonzero_pts_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("video-only fixture opens");
        let permit = budget.admit(PlaybackWork::Open).expect("poster admission");
        let first = match decoder
            .decode_frame_at(
                Duration::from_secs(60),
                PlaybackAuthorization::Admitted(&permit),
            )
            .expect("decode through EOF")
        {
            DecodeOutcome::Frame(frame) => frame,
            _ => panic!("expected the first due frame"),
        };
        assert!(!decoder.video_finished(), "EOF left frames ready to drain");
        player.decoder = Some(decoder);
        player.state = PlaybackState::Playing;
        let mut delivered = vec![first.presentation_time];

        for _ in 0..1_000 {
            if player.state() == PlaybackState::Finished {
                break;
            }
            if let Some(frame) = player
                .advance_and_decode()
                .expect("drain ready frames")
                .into_frame()
            {
                delivered.push(frame.presentation_time);
            }
        }

        assert!(delivered.len() > 2, "EOF stranded ready frames");
        assert!(
            delivered.windows(2).all(|pair| pair[0] < pair[1]),
            "ready frames were duplicated or reordered: {delivered:?}"
        );
        assert_eq!(player.state(), PlaybackState::Finished);
    }

    #[cfg(feature = "video")]
    #[test]
    fn timed_decode_preserves_every_due_frame() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1_000_000, Duration::from_secs(60), &now);
        let mut decoder = ffmpeg_impl::VideoDecoderInner::open(
            &nonzero_pts_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("video-only fixture opens");
        let permit = budget.admit(PlaybackWork::Open).expect("poster admission");
        assert!(matches!(
            decoder
                .decode_frame_at(Duration::ZERO, PlaybackAuthorization::Admitted(&permit))
                .expect("poster frame"),
            DecodeOutcome::Frame(_)
        ));

        let mut delivered = Vec::new();
        for _ in 0..4 {
            match decoder
                .decode_frame_at(
                    Duration::from_millis(250),
                    PlaybackAuthorization::Admitted(&permit),
                )
                .expect("fixed-target decode")
            {
                DecodeOutcome::Frame(frame) => delivered.push(frame.presentation_time),
                DecodeOutcome::Pending => break,
                DecodeOutcome::RetryAfter(delay) => {
                    panic!("admitted decode unexpectedly retried after {delay:?}")
                }
                DecodeOutcome::EndOfStream => panic!("decode reached EOF before the pending frame"),
            }
        }

        assert_eq!(
            delivered,
            vec![Duration::from_millis(100), Duration::from_millis(200)]
        );
    }

    #[cfg(feature = "video")]
    fn assert_appended_samples_eq(
        actual_decoder: &ffmpeg_impl::VideoDecoderInner,
        expected_decoder: &ffmpeg_impl::VideoDecoderInner,
    ) {
        let actual = actual_decoder
            .audio_appended_chunks()
            .expect("actual chunks")
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let expected = expected_decoder
            .audio_appended_chunks()
            .expect("expected chunks")
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(actual.len(), expected.len(), "appended sample count");
        if actual != expected {
            let mismatch = actual
                .iter()
                .zip(expected.iter())
                .position(|(actual, expected)| actual != expected);
            let index = mismatch.expect("mismatch index");

            panic!(
                "appended sample mismatch at {index}: actual={:?} expected={:?}",
                actual[index], expected[index]
            );
        }
    }

    #[cfg(feature = "video")]
    #[test]
    fn audio_pump_retry_preserves_samples_without_duplicates() {
        fn drive(
            decoder: &mut ffmpeg_impl::VideoDecoderInner,
            budget: &PlaybackBudget,
            now: &std::sync::Arc<std::sync::Mutex<std::time::Instant>>,
            start: std::time::Instant,
            next_step: &mut u64,
            target: Duration,
        ) -> usize {
            let mut retries = 0;
            for _ in 0..512 {
                *next_step += 1;
                *now.lock().expect("test clock lock") =
                    start + Duration::from_millis(10 * *next_step);
                match decoder
                    .pump_audio_until(target, PlaybackAuthorization::Metered(budget))
                    .expect("budget retry is not an audio failure")
                {
                    Some(delay) => {
                        assert_eq!(delay, Duration::from_millis(10));
                        retries += 1;
                    }
                    None => return retries,
                }
            }
            panic!("audio pump did not finish after 512 manual-clock refills")
        }

        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let mut decoder = ffmpeg_impl::VideoDecoderInner::open(
            &opus_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("audio fixture opens");
        let mut control = ffmpeg_impl::VideoDecoderInner::open(
            &opus_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("control fixture opens");
        let control_budget = PlaybackBudget::default();
        let first_control_permit = control_budget
            .admit(PlaybackWork::Open)
            .expect("first control admission");
        let second_control_permit = control_budget
            .admit(PlaybackWork::Open)
            .expect("second control admission");
        let mut step = 0;

        let retries = drive(
            &mut decoder,
            budget.as_ref(),
            &now,
            start,
            &mut step,
            Duration::from_millis(300),
        );
        assert!(retries > 0, "the tiny allowance forces inner retries");
        assert!(decoder.audio_appended().expect("audio pipeline") > Duration::ZERO);
        assert_eq!(
            control
                .pump_audio_until(
                    Duration::from_millis(300),
                    PlaybackAuthorization::Admitted(&first_control_permit),
                )
                .expect("control pump"),
            None
        );
        assert_eq!(
            decoder.audio_appended(),
            control.audio_appended(),
            "retrying must not duplicate or drop the first audio chunk"
        );
        assert_appended_samples_eq(&decoder, &control);

        drive(
            &mut decoder,
            budget.as_ref(),
            &now,
            start,
            &mut step,
            Duration::from_millis(600),
        );
        assert_eq!(
            control
                .pump_audio_until(
                    Duration::from_millis(600),
                    PlaybackAuthorization::Admitted(&second_control_permit),
                )
                .expect("control pump"),
            None
        );
        assert_eq!(
            decoder.audio_appended(),
            control.audio_appended(),
            "all resumed samples match the admitted control exactly"
        );
        assert_appended_samples_eq(&decoder, &control);
        let appended = decoder.audio_appended();
        *now.lock().expect("test clock lock") = start + Duration::from_millis(10_000);
        assert_eq!(
            decoder
                .pump_audio_until(
                    Duration::from_millis(600),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("completed target stays complete"),
            None
        );
        assert_eq!(decoder.audio_appended(), appended);
    }

    #[cfg(feature = "video")]
    #[test]
    fn real_audio_and_video_work_share_one_exhausted_allowance() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let mut decoder = ffmpeg_impl::VideoDecoderInner::open(
            &opus_fixture(),
            None,
            Arc::new(AtomicBool::new(false)),
        )
        .expect("audio/video fixture opens");

        assert_eq!(
            decoder
                .pump_audio_until(
                    Duration::from_millis(300),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("audio retry"),
            Some(Duration::from_millis(10))
        );
        assert!(matches!(
            decoder
                .decode_frame_at(
                    Duration::ZERO,
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("video sees the same allowance"),
            DecodeOutcome::RetryAfter(delay) if delay == Duration::from_millis(10)
        ));
    }

    #[cfg(feature = "video")]
    #[test]
    fn video_dimensions_are_budgeted_before_allocation() {
        let max = hkask_media::media_limits::MAX_VIDEO_FRAME_DIMENSION;
        assert_eq!(
            ffmpeg_impl::validated_frame_bytes(max, max).unwrap(),
            max as usize * max as usize * 4
        );
        assert!(ffmpeg_impl::validated_frame_bytes(max + 1, 1).is_err());
        assert!(ffmpeg_impl::validated_frame_bytes(1, max + 1).is_err());
        assert!(ffmpeg_impl::validated_frame_bytes(0, 1).is_err());
        assert!(ffmpeg_impl::validated_frame_bytes(1, 0).is_err());
    }

    /// Serve `fixture` over loopback HTTP: `/redirect` answers 302 to
    /// `/final.mp4`, which answers the bytes. Used to prove the decoder's
    /// redirect policy is enforced by FFmpeg itself, not just by the caller's
    /// URL admission.
    #[cfg(feature = "video")]
    fn spawn_redirect_fixture(
        fixture: Vec<u8>,
    ) -> (
        String,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{Read as _, Write as _};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind fixture");
        listener.set_nonblocking(true).expect("nonblocking fixture");
        let addr = listener.local_addr().expect("fixture addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let handle = std::thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut request = [0u8; 1024];
                        let read = stream.read(&mut request).unwrap_or(0);
                        let request = String::from_utf8_lossy(&request[..read]);
                        let is_redirect = request
                            .lines()
                            .next()
                            .is_some_and(|line| line.starts_with("GET /redirect "));
                        if is_redirect {
                            let response = format!(
                                "HTTP/1.1 302 Found\r\nLocation: http://{addr}/final.mp4\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(response.as_bytes());
                        } else {
                            let header = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                fixture.len()
                            );
                            let _ = stream.write_all(header.as_bytes());
                            let _ = stream.write_all(&fixture);
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://{addr}"), stop, handle)
    }

    /// expect: "A public media URL cannot redirect the decoder to another
    /// destination" [P4]
    ///
    /// The control opens with plain `ffmpeg::format::input` and follows the
    /// loopback redirect, proving the fixture is reachable. The production
    /// helper must refuse the same URL: `max_redirects=0` makes FFmpeg's HTTP
    /// protocol fail on the first 3xx instead of opening the target.
    /// expect: "FFmpeg receives the same canonical URL the SSRF guard
    /// validated, not a parser-differential spelling" [P4]
    #[test]
    #[cfg(feature = "video")]
    fn canonical_http_url_matches_the_ssrf_parser() {
        assert_eq!(
            ffmpeg_impl::canonical_http_url("http:/example.com/video.mp4").as_deref(),
            Some("http://example.com/video.mp4")
        );
        assert_eq!(
            ffmpeg_impl::canonical_http_url("http://example.com\\@127.0.0.1:18081/redir")
                .as_deref(),
            Some("http://example.com/@127.0.0.1:18081/redir")
        );
        assert_eq!(ffmpeg_impl::canonical_http_url("/tmp/local.mp4"), None);
    }

    /// expect: "A non-canonical HTTP spelling cannot re-enable redirects, and
    /// a manifest served under a media extension cannot make FFmpeg fetch
    /// its segment URIs" [P4]
    #[test]
    #[cfg(feature = "video")]
    fn ffmpeg_input_rejects_noncanonical_http_and_manifest_content() {
        use std::sync::atomic::Ordering;

        // `http:/host/path` is accepted by FFmpeg as HTTP; the URL parser
        // must still recognize the scheme so redirects stay capped.
        let fixture = std::fs::read(playback_fixture()).expect("read playback fixture");
        let (base, stop, handle) = spawn_redirect_fixture(fixture);
        let noncanonical = format!("http:/{}", base.trim_start_matches("http://"));
        let noncanonical = format!("{}/redirect", noncanonical.trim_end_matches('/'));
        let refused = ffmpeg_impl::open_input(
            std::path::Path::new(&noncanonical),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        assert!(
            refused.is_err(),
            "non-canonical HTTP spelling must keep redirects disabled"
        );

        // A manifest body served as `.mp4`: the demuxer whitelist, not the
        // extension, must refuse it before FFmpeg fetches segment URIs.
        let manifest = b"#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXTINF:10,\nhttp://127.0.0.1:1/segment.ts\n#EXT-X-ENDLIST\n".to_vec();
        let (base, stop_manifest, handle_manifest) = spawn_redirect_fixture(manifest);
        let manifest_url = format!("{base}/final.mp4");
        let refused = ffmpeg_impl::open_input(
            std::path::Path::new(&manifest_url),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        stop_manifest.store(true, Ordering::Relaxed);
        handle_manifest.join().expect("manifest fixture joins");
        assert!(
            refused.is_err(),
            "HLS content under a media extension must be refused by the demuxer whitelist"
        );

        stop.store(true, Ordering::Relaxed);
        handle.join().expect("fixture thread joins");
    }

    /// expect: "The network-manifest demuxer exclusion also covers local files"
    /// [P4]
    ///
    /// `VideoPlayer::open` reaches `open_input` with a local path too. The
    /// control opens a locally generated HLS playlist through plain FFmpeg;
    /// the production helper must refuse the same file because its `hls`
    /// demuxer is not in the whitelist, rather than relying on the input
    /// protocol's default restrictions.
    #[test]
    #[cfg(feature = "video")]
    fn ffmpeg_network_guard_version_floor_fails_closed() {
        let floor = ffmpeg_impl::MIN_LIBAVFORMAT_VERSION;
        assert!(ffmpeg_impl::ensure_ffmpeg_enforces_network_guards(floor - 1).is_err());
        assert!(ffmpeg_impl::ensure_ffmpeg_enforces_network_guards(floor).is_ok());
    }

    #[test]
    #[cfg(feature = "video")]
    fn ffmpeg_input_applies_network_demuxer_whitelist_to_local_files() {
        let directory = tempfile::tempdir().expect("tempdir");
        let manifest_path = directory.path().join("playlist.m3u8");
        // Blocking spawn is acceptable in a test, matching the BGRA
        // ground-truth test below.
        #[allow(clippy::disallowed_methods)]
        let generated = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(playback_fixture())
            .args([
                "-c",
                "copy",
                "-f",
                "hls",
                "-hls_time",
                "10",
                "-hls_list_size",
                "0",
            ])
            .arg(&manifest_path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(
            generated.status.success(),
            "ffmpeg HLS fixture generation failed: {}",
            String::from_utf8_lossy(&generated.stderr)
        );

        ffmpeg_next::init().expect("ffmpeg init");
        let control = ffmpeg_next::format::input(&manifest_path);
        assert!(
            control.is_ok(),
            "control: plain FFmpeg should open the local HLS manifest: {:?}",
            control.err()
        );
        drop(control);

        let refused = ffmpeg_impl::open_input(
            &manifest_path,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        assert!(
            refused.is_err(),
            "a local manifest must not reach FFmpeg's network-manifest demuxer"
        );
    }

    #[test]
    #[cfg(feature = "video")]
    fn ffmpeg_input_refuses_http_redirects() {
        use std::sync::atomic::Ordering;

        let fixture = std::fs::read(playback_fixture()).expect("read playback fixture");
        let (base, stop, handle) = spawn_redirect_fixture(fixture);
        let redirect_url = format!("{base}/redirect");
        let redirect_path = std::path::Path::new(&redirect_url);

        ffmpeg_next::init().expect("ffmpeg init");
        let control = ffmpeg_next::format::input(redirect_path);
        assert!(
            control.is_ok(),
            "control: plain FFmpeg should follow the loopback redirect: {:?}",
            control.err()
        );
        drop(control);

        let refused = ffmpeg_impl::open_input(
            redirect_path,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().expect("fixture thread joins");
        assert!(
            refused.is_err(),
            "the production input must refuse the redirect instead of opening the target"
        );
    }

    #[test]
    #[cfg(feature = "video")]
    fn cancel_flag_aborts_a_blocking_ffmpeg_open() {
        ffmpeg_next::init().expect("ffmpeg init");
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let result = ffmpeg_impl::open_input(&playback_fixture(), cancel);
        assert!(
            result.is_err(),
            "a set cancel flag must abort the open through the interrupt callback"
        );
    }

    /// Channel order regression: our decoded frame must match the ffmpeg
    /// CLI's BGRA extraction of the same frame pixel-for-pixel. This pins the
    /// RGBA→BGRA fix — feeding GPUI's RenderImage RGBA swaps red and blue.
    #[cfg(feature = "video")]
    #[test]
    fn decoded_frame_matches_ffmpeg_cli_bgra_ground_truth() {
        let path = opus_fixture();
        let reference_path = std::env::temp_dir().join("hkask_playback_opus_bgra_ref.bin");
        // Blocking spawn is acceptable in a test (bounded, no GPUI executor
        // on this thread) — same justification as the ytdlp detect probe.
        #[allow(clippy::disallowed_methods)]
        let extraction = std::process::Command::new("ffmpeg")
            .arg("-y")
            .arg("-ss")
            .arg("0.5")
            .arg("-i")
            .arg(&path)
            .arg("-frames:v")
            .arg("1")
            .arg("-f")
            .arg("rawvideo")
            .arg("-pix_fmt")
            .arg("bgra")
            .arg(&reference_path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(
            extraction.status.success(),
            "ffmpeg CLI extraction failed: {}",
            String::from_utf8_lossy(&extraction.stderr)
        );

        let mut player = test_video_player();
        player.open(&path).expect("open");
        player.play();
        // Position the shared timeline at the reference extraction point —
        // `seek` (not accumulated deltas) lands on a specific timestamp.
        player.seek(Duration::from_millis(500));
        let frame = player
            .advance_and_decode()
            .expect("advance")
            .into_frame()
            .expect("frame decoded");
        let reference = std::fs::read(&reference_path).expect("read reference");

        assert_eq!(frame.width, 640);
        assert_eq!(frame.height, 480);
        assert_eq!(frame.bgra.len(), reference.len());
        // Compare a spread of pixels, not every byte — encoders may differ by
        // rounding between the CLI and library paths; exact channel ORDER is
        // what this pins.
        for (x, y) in [(320, 200), (100, 400), (320, 240), (50, 50), (600, 460)] {
            let index = (y * frame.width as usize + x) * 4;
            let ours = (
                frame.bgra[index],
                frame.bgra[index + 1],
                frame.bgra[index + 2],
            );
            let reference_pixel = (reference[index], reference[index + 1], reference[index + 2]);
            // Tolerance: same channel order, near-identical values.
            let close = ours.0.abs_diff(reference_pixel.0) <= 2
                && ours.1.abs_diff(reference_pixel.1) <= 2
                && ours.2.abs_diff(reference_pixel.2) <= 2;
            assert!(
                close,
                "pixel ({x},{y}): ours (B,G,R)={ours:?} vs CLI (B,G,R)={reference_pixel:?} — channel order or color regression"
            );
        }
    }

    /// expect: Opening a video shows its first frame without starting playback.
    /// [P1] Motivating: the operator can inspect media before choosing to play it.
    /// pre: the source contains at least one decodable video frame.
    /// post: `open` returns that frame and the player remains non-playing.
    /// [P2] Constraining: opening media never starts unsolicited audio.
    #[cfg(feature = "video")]
    #[test]
    fn opening_video_returns_first_frame_while_paused() {
        let path = playback_fixture();
        let mut player = test_video_player();
        let frame = player.open(&path).expect("open returns the poster frame");

        assert!(frame.width > 0 && frame.height > 0);
        assert!(!player.is_playing(), "opening a video must not autoplay");
    }

    /// expect: Playback presents each frame only when the media clock reaches
    /// that frame's presentation timestamp.
    /// [P1] Motivating: video motion follows the source timeline instead of
    /// racing ahead while the transport position remains unchanged.
    /// pre: the source has a poster at 0ms and its next frame at 100ms.
    /// post: an immediate playback tick emits no post-poster frame.
    /// [P9] Constraining: decoder throughput cannot advance presentation time.
    #[cfg(feature = "video")]
    #[test]
    fn future_frame_waits_for_its_presentation_timestamp() {
        let path = playback_fixture();
        let mut player = test_video_player();
        player.open(&path).expect("open returns the poster frame");
        player.play();

        let frame = player
            .advance_and_decode()
            .expect("early playback tick is not a decode failure")
            .into_frame();

        assert!(
            frame.is_none(),
            "the 100ms frame must remain pending while the media clock is before 100ms"
        );
    }

    /// expect: A valid video whose timestamps begin after zero still opens on
    /// its earliest frame and plays on a timeline relative to that frame.
    /// [P1] Motivating: timestamp pacing works for real media regardless of the
    /// container's absolute timestamp origin.
    /// pre: the source's first three frames have PTS 1000ms, 1100ms, and 1200ms.
    /// post: opening returns the 1000ms source frame as presentation time zero.
    /// [P9] Constraining: normalization preserves relative frame intervals.
    #[cfg(feature = "video")]
    #[test]
    fn nonzero_source_pts_is_normalized_to_the_playback_timeline() {
        let mut player = test_video_player();
        let frame = player
            .open(&nonzero_pts_fixture())
            .expect("non-zero PTS source opens on its earliest frame");

        assert_eq!(frame.presentation_time, Duration::ZERO);
        assert!(!player.is_playing());
    }

    /// expect: Seeking a paused video immediately presents the frame at the
    /// requested media position without requiring Play.
    /// [P1] Motivating: scrubbing gives visible feedback while media is paused.
    /// pre: the 600ms fixture is opened and remains paused.
    /// post: seeking to 500ms yields the 500ms frame and playback stays paused.
    /// [P9] Constraining: the sought frame belongs to the new seek generation.
    #[cfg(feature = "video")]
    #[test]
    fn paused_seek_decodes_and_delivers_the_sought_frame() {
        let path = playback_fixture();
        let mut player = WidgetVideoPlayer::new().expect("worker starts");
        player.open(&path);
        let open_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < open_deadline {
            if player.poll().has_opened() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        player.seek(Duration::from_millis(500));
        let seek_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut sought_frame = None;
        while std::time::Instant::now() < seek_deadline {
            if let Some(frame) = player.poll().frame {
                sought_frame = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let frame = sought_frame.expect("paused seek delivers a frame");
        assert_eq!(frame.presentation_time, Duration::from_millis(500));
        assert!(!player.is_playing(), "paused seek does not start playback");
    }

    /// expect: Foreground starvation cannot accumulate more than one full
    /// decoded frame per video player.
    /// [P9] Motivating: busy editor frames cannot turn video decoding into an
    /// unbounded memory or foreground-drain queue.
    /// pre: playback advances while the foreground does not poll for 450ms.
    /// post: pending-frame high-water is one and bounded polling drains the latest frame.
    /// [P1] Constraining: coalescing may replace stale frames but never duplicate them.
    #[cfg(feature = "video")]
    #[test]
    fn worker_frame_backlog_is_bounded_to_latest_frame() {
        let path = playback_fixture();
        let mut player = WidgetVideoPlayer::new().expect("worker starts");
        player.open(&path);
        let open_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < open_deadline {
            if player.poll().has_opened() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        player.play();
        std::thread::sleep(Duration::from_millis(450));
        let stats = player.delivery_stats();
        assert_eq!(stats.max_pending_frames, 1);
        assert_eq!(stats.pending_frames, 1);
        assert!(
            stats.replaced_frames > 0,
            "later due frames should replace an unconsumed earlier frame"
        );
        let delivery_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut latest_frame = None;
        while std::time::Instant::now() < delivery_deadline && latest_frame.is_none() {
            let poll = player.poll();
            if poll.frame.is_some() {
                latest_frame = poll.frame;
            } else if let Some(retry_after) = poll.retry_after {
                std::thread::sleep(retry_after.max(Duration::from_millis(1)));
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert!(
            latest_frame.is_some(),
            "latest frame is delivered within the retry bound: stats={:?}",
            player.delivery_stats()
        );
        assert!(
            player.poll().frame.is_none(),
            "the mailbox contains no stale frame backlog"
        );
    }

    /// expect: Frame coalescing never discards playback lifecycle outcomes.
    /// [P1] Motivating: a delayed foreground still observes that media opened
    /// and completed instead of seeing an unexplained final frame.
    /// pre: a complete short video plays while foreground polling is delayed.
    /// post: bounded polling eventually reports both Opened and Completed exactly once.
    /// [P9] Constraining: terminal outcomes close rather than reinforce polling.
    #[cfg(feature = "video")]
    #[test]
    fn lifecycle_events_survive_frame_coalescing() {
        let path = playback_fixture();
        let mut player = WidgetVideoPlayer::new().expect("worker starts");
        player.open(&path);
        player.play();
        std::thread::sleep(Duration::from_millis(450));

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut opened_count = 0;
        let mut completed_count = 0;
        while std::time::Instant::now() < deadline && completed_count == 0 {
            let poll = player.poll();
            opened_count += usize::from(poll.has_opened());
            completed_count += usize::from(poll.has_completed());
            if completed_count == 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        assert_eq!(
            opened_count, 1,
            "opened event remains observable exactly once"
        );
        assert_eq!(
            completed_count, 1,
            "completed event remains observable exactly once"
        );
        assert_eq!(
            player.position(),
            player.duration(),
            "completed playback reports its media duration exactly"
        );
        let final_poll = player.poll();
        assert!(!final_poll.has_opened(), "opened is not repeated");
        assert!(!final_poll.has_completed(), "completed is not repeated");
    }

    /// expect: Delivery statistics count only frames accepted by the foreground,
    /// not stale mailbox entries rejected by generation or sequence checks.
    /// [P9] Motivating: benchmark counts describe visible work rather than queue removal.
    /// pre: a mailbox frame has a sequence older than the player's accepted sequence.
    /// post: polling rejects it and leaves consumed frame count unchanged.
    /// [P1] Constraining: stale media cannot appear successful in performance evidence.
    #[test]
    fn rejected_stale_frame_is_not_counted_as_consumed() {
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (_event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(1);
        frames.publish(
            Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::ZERO,
            }),
            VideoSnapshot {
                state: PlaybackState::Playing,
                position: Duration::ZERO,
                duration: Duration::from_secs(1),
            },
            1,
            1,
        );
        let mut player = widget_player_for_test(default_test_budget(), commands, events, frames);
        player.state = PlaybackState::Playing;
        player.duration = Duration::from_secs(1);
        player.generation = 1;
        player.last_transport_sequence = 2;
        player.last_frame_sequence = 2;

        assert!(player.poll().frame.is_none());
        assert_eq!(player.delivery_stats().consumed_frames, 0);
    }

    /// expect: Polling returns every lifecycle outcome for the current source
    /// generation in producer order.
    /// [P1] Motivating: distinct failures are never overwritten into one vague
    /// terminal result when the foreground is delayed.
    /// pre: two failures are queued before one foreground poll.
    /// post: both failure payloads are returned in FIFO order.
    /// [P9] Constraining: frame coalescing never applies to lifecycle outcomes.
    #[test]
    fn polling_preserves_repeated_lifecycle_events_in_order() {
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        event_sender
            .send(VideoWorkerEvent::Failed {
                generation: 7,
                sequence: 1,
                error: "first".to_string(),
            })
            .expect("first event queues");
        event_sender
            .send(VideoWorkerEvent::Failed {
                generation: 7,
                sequence: 2,
                error: "second".to_string(),
            })
            .expect("second event queues");
        let mut player = widget_player_for_test(
            default_test_budget(),
            commands,
            events,
            LatestFrameMailbox::default(),
        );
        player.state = PlaybackState::Playing;
        player.generation = 7;

        assert_eq!(
            player.poll().events,
            vec![
                VideoPlaybackEvent::Failed("first".to_string()),
                VideoPlaybackEvent::Failed("second".to_string()),
            ]
        );
    }

    #[test]
    fn foreground_flood_partially_drains_and_resumes_without_duplicates() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(2, Duration::from_millis(10), &now);
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        for (sequence, error) in [(2, "one"), (3, "two"), (4, "three"), (5, "four")] {
            event_sender
                .send(VideoWorkerEvent::Failed {
                    generation: 7,
                    sequence,
                    error: error.to_string(),
                })
                .expect("event queues");
        }
        let frames = LatestFrameMailbox::default();
        frames.invalidate(7);
        frames.publish(
            Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::ZERO,
            }),
            VideoSnapshot {
                state: PlaybackState::Playing,
                position: Duration::ZERO,
                duration: Duration::from_secs(1),
            },
            7,
            1,
        );
        let mut player = widget_player_for_test(budget, commands, events, frames);
        player.state = PlaybackState::Playing;
        player.duration = Duration::from_secs(1);
        player.generation = 7;

        let first = player.poll();
        assert!(first.frame.is_some());
        assert_eq!(
            first.events,
            vec![VideoPlaybackEvent::Failed("one".to_string())]
        );
        assert_eq!(first.retry_after, Some(Duration::from_millis(10)));

        let repeated = player.poll();
        assert!(repeated.frame.is_none());
        assert!(repeated.events.is_empty());
        assert_eq!(repeated.retry_after, Some(Duration::from_millis(10)));
        *now.lock().expect("test clock lock") = start + Duration::from_millis(4);
        assert_eq!(player.poll().retry_after, Some(Duration::from_millis(6)));

        *now.lock().expect("test clock lock") = start + Duration::from_millis(10);
        let resumed = player.poll();
        assert!(resumed.frame.is_none());
        assert_eq!(resumed.retry_after, Some(Duration::from_millis(10)));
        assert_eq!(
            resumed.events,
            vec![
                VideoPlaybackEvent::Failed("two".to_string()),
                VideoPlaybackEvent::Failed("three".to_string()),
            ]
        );
        *now.lock().expect("test clock lock") = start + Duration::from_millis(20);
        let final_poll = player.poll();
        assert_eq!(final_poll.retry_after, None);
        assert_eq!(
            final_poll.events,
            vec![VideoPlaybackEvent::Failed("four".to_string())]
        );
        let empty = player.poll();
        assert!(empty.frame.is_none());
        assert!(empty.events.is_empty());
        assert_eq!(empty.retry_after, None);
        assert_eq!(player.delivery_stats().consumed_frames, 1);
    }

    #[test]
    fn disconnected_flush_rejects_transport_without_restarting() {
        let (commands, command_receiver) = std::sync::mpsc::channel();
        drop(command_receiver);
        let (_event_sender, events) = std::sync::mpsc::channel();
        let mut player = widget_player_for_test(
            default_test_budget(),
            commands,
            events,
            LatestFrameMailbox::default(),
        );
        player.state = PlaybackState::Stopped;

        assert!(!player.play());
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(!player.pause());
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(!player.set_speed(2.0));
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(player.worker_disconnected_reported);

        let poll = player.poll();
        assert_eq!(
            poll.error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(player.poll().error().is_none());
    }

    #[test]
    fn disconnection_invalidates_queued_snapshots() {
        let (commands, command_receiver) = std::sync::mpsc::channel();
        drop(command_receiver);
        let (_event_sender, events) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        frames.invalidate(0);
        frames.publish(
            Some(DecodedFrame {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
                presentation_time: Duration::ZERO,
            }),
            VideoSnapshot {
                state: PlaybackState::Playing,
                position: Duration::ZERO,
                duration: Duration::from_secs(1),
            },
            0,
            1,
        );
        let mut player = widget_player_for_test(default_test_budget(), commands, events, frames);
        player.state = PlaybackState::Stopped;

        assert!(!player.play());
        let poll = player.poll();
        assert_eq!(
            poll.error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert!(poll.frame.is_none());
        assert_eq!(player.state, PlaybackState::Stopped);
        let later = player.poll();
        assert!(later.frame.is_none());
        assert!(later.events.is_empty());
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(!player.has_pending_commands());
    }

    #[test]
    fn exhausted_disconnect_rejects_transport_without_retry_loop() {
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1, Duration::from_secs(60), &now);
        budget
            .charge(PlaybackWork::Command)
            .expect("spend allowance");
        let (commands, command_receiver) = std::sync::mpsc::channel();
        drop(command_receiver);
        let (_event_sender, events) = std::sync::mpsc::channel();
        let mut player =
            widget_player_for_test(budget, commands, events, LatestFrameMailbox::default());
        player.state = PlaybackState::Stopped;

        assert!(!player.play());
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(player.retry_after.is_none());
        assert!(player.worker_disconnected_reported);
        let retry = player.poll();
        assert!(retry.retry_after.is_some());
        assert!(player.has_pending_commands());

        *now.lock().expect("test clock lock") += Duration::from_secs(60);
        let poll = player.poll();
        assert_eq!(
            poll.error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert!(!player.has_pending_commands());

        assert!(
            !player.open(&playback_fixture()),
            "reopen is rejected after disconnect"
        );
        assert!(player.pending_error.is_some());
        *now.lock().expect("test clock lock") += Duration::from_secs(60);
        let reopened = player.poll();
        assert_eq!(
            reopened.error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert_eq!(player.state, PlaybackState::Stopped);
        assert!(!player.has_pending_commands());
    }

    /// expect: Unexpected worker disconnection is a visible fatal outcome
    /// delivered once rather than an endless empty poll.
    /// [P1] Motivating: a broken playback worker explains why video stopped.
    /// pre: the lifecycle sender disconnects while the player remains alive.
    /// post: the first poll reports failure and later polls do not repeat it.
    /// [P9] Constraining: terminal feedback closes the polling loop.
    #[test]
    fn worker_disconnection_surfaces_one_fatal_event() {
        let (commands, _command_receiver) = std::sync::mpsc::channel();
        let (event_sender, events) = std::sync::mpsc::channel();
        drop(event_sender);
        let mut player = widget_player_for_test(
            default_test_budget(),
            commands,
            events,
            LatestFrameMailbox::default(),
        );
        player.state = PlaybackState::Playing;
        player.pending_transport_acks = 1;

        assert_eq!(
            player.poll().error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert!(
            player.poll().error().is_none(),
            "fatal event is delivered once"
        );
        assert!(!player.is_playing(), "disconnection is terminal");
        assert_eq!(player.pending_transport_acks, 0);
    }

    /// expect: Replacing a source invalidates its unconsumed frame and
    /// lifecycle outcomes before the replacement finishes opening.
    /// [P1] Motivating: a failed replacement never displays or announces the
    /// prior asset as if it belonged to the new request.
    /// pre: valid source A opens without polling, then missing source B replaces it.
    /// post: the first poll reports B's failure with no A frame or Opened outcome.
    /// [P9] Constraining: asynchronous feedback is scoped to its source generation.
    #[test]
    fn replacement_open_invalidates_unconsumed_prior_generation() {
        let path = playback_fixture();
        let mut player = WidgetVideoPlayer::new().expect("worker starts");
        player.open(&path);
        std::thread::sleep(Duration::from_millis(100));
        player.open(std::path::Path::new("/definitely/missing/replacement.mp4"));
        std::thread::sleep(Duration::from_secs(1));

        let poll = player.poll();
        assert!(poll.error().is_some(), "replacement failure is surfaced");
        assert!(poll.frame.is_none(), "prior source frame is invalidated");
        assert!(
            !poll.has_opened(),
            "prior source Opened event is invalidated"
        );
    }

    /// expect: A failed replacement open cannot revive frames from the prior
    /// source, and the worker remains reusable for a later valid open.
    /// [P1] Motivating: media widgets never display or play a stale asset after
    /// reporting that a new asset failed to load.
    /// pre: one valid source is followed by one missing source.
    /// post: the failed source emits no stale frame; reopening succeeds.
    #[cfg(feature = "video")]
    #[test]
    fn worker_discards_prior_media_when_replacement_open_fails() {
        let path = playback_fixture();
        let mut player = WidgetVideoPlayer::new().expect("worker starts");
        player.open(&path);
        let open_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut initially_opened = false;
        while std::time::Instant::now() < open_deadline {
            if player.poll().has_opened() {
                initially_opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(initially_opened, "initial source opens");

        player.open(std::path::Path::new("/definitely/missing/replacement.mp4"));
        let failure_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut failed = false;
        while std::time::Instant::now() < failure_deadline {
            if player.poll().error().is_some() {
                failed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(failed, "replacement failure is surfaced");

        player.play();
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            player.poll().frame.is_none(),
            "the prior source cannot emit frames after replacement failure"
        );
        player.stop();

        player.open(&path);
        let reopen_deadline = std::time::Instant::now() + Duration::from_secs(2);
        let mut reopened = false;
        while std::time::Instant::now() < reopen_deadline {
            if player.poll().has_opened() {
                reopened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(reopened, "worker accepts a valid source after failure");
    }

    /// The fixture carries an opus audio track — opening it must set up the
    /// audio pipeline (a video player without audio is not a video player).
    #[cfg(feature = "video")]
    #[test]
    fn opening_video_with_audio_stream_sets_up_audio_pipeline() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let path = opus_fixture();
        let mut player = test_video_player();
        player.open(&path).expect("open");
        assert!(
            player.has_audio(),
            "fixture has an audio stream — has_audio must be true"
        );
    }

    /// A fast-draining sink must not move the high-water mark while one
    /// `pump_until` call is in flight: the target is computed from one
    /// consumed/queued snapshot, and the next call takes a fresh one.
    #[cfg(feature = "video")]
    #[test]
    fn pump_target_is_fixed_for_one_snapshot() {
        let requested = Duration::ZERO;
        let queued_until_ms = 1_000;
        let initial_queued = Duration::from_millis(400);

        let target =
            ffmpeg_impl::AudioPipeline::pump_target_ms(requested, queued_until_ms, initial_queued);
        // consumed_absolute = 1000 - 400 = 600ms; plus AUDIO_LEAD (300ms).
        assert_eq!(target, 900);
        // Recomputing after the sink drains the queue would produce 1300ms.
        // The caller keeps the 900ms snapshot, so this value must not be
        // used to move the in-flight target.
        assert_eq!(
            ffmpeg_impl::AudioPipeline::pump_target_ms(requested, queued_until_ms, Duration::ZERO),
            1_300
        );
        assert_eq!(
            ffmpeg_impl::AudioPipeline::pump_target_ms(
                Duration::from_millis(2_000),
                queued_until_ms,
                initial_queued,
            ),
            2_000,
            "an explicit playback target still dominates the lead"
        );
    }

    #[test]
    fn presentation_position_stops_at_known_duration() {
        let mut player = test_video_player();
        let now = player.now();
        player.timeline.rebase(Duration::from_secs(12), now, false);
        player.duration = Duration::from_secs(10);
        assert_eq!(
            player.presentation_position(),
            Duration::from_secs(10),
            "known duration bounds the presentation position"
        );

        player.duration = Duration::ZERO;
        assert_eq!(
            player.presentation_position(),
            Duration::from_secs(12),
            "unknown duration stays unbounded"
        );
    }

    #[test]
    fn manual_clock_drives_one_anchored_timeline() {
        let now = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1_000, Duration::from_secs(60), &now);
        let clock_now = Arc::clone(&now);
        let mut player =
            VideoPlayer::with_clocks(budget, move || *clock_now.lock().expect("test clock lock"));
        player.state = PlaybackState::Playing;
        player
            .timeline
            .rebase(Duration::from_millis(500), start, true);

        *now.lock().expect("test clock lock") = start + Duration::from_millis(200);
        assert_eq!(player.position(), Duration::from_millis(700));
        player.set_speed(1.5).expect("set manual timeline rate");
        assert_eq!(player.position(), Duration::from_millis(700));
        *now.lock().expect("test clock lock") = start + Duration::from_millis(300);
        assert_eq!(player.position(), Duration::from_millis(850));
    }

    #[cfg(feature = "video")]
    #[test]
    fn timeline_sync_uses_the_supplied_observation_instant() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        player.open(&opus_fixture()).expect("open fixture");
        player.set_virtual_audio_consumed(Duration::from_millis(160));
        *now.lock().expect("test clock lock") = start + Duration::from_millis(100);
        let observed_at = start + Duration::from_millis(50);

        player.sync_timeline_at(observed_at);

        assert_eq!(player.timeline.anchor_wall, observed_at);
        assert_eq!(player.timeline.anchor_media, Duration::from_millis(160));
    }

    #[cfg(feature = "video")]
    #[test]
    fn pause_rebases_from_the_latest_audio_observation() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        player.open(&opus_fixture()).expect("open fixture");
        player.set_virtual_audio_consumed(Duration::from_millis(100));
        player.play();
        *now.lock().expect("test clock lock") = start + Duration::from_millis(50);
        player.set_virtual_audio_consumed(Duration::from_millis(160));

        player.pause();

        assert_eq!(player.position(), Duration::from_millis(160));
    }

    #[cfg(feature = "video")]
    #[test]
    fn rate_change_rebases_from_the_latest_audio_observation() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        player.open(&opus_fixture()).expect("open fixture");
        player.set_virtual_audio_consumed(Duration::from_millis(100));
        player.play();
        *now.lock().expect("test clock lock") = start + Duration::from_millis(50);
        player.set_virtual_audio_consumed(Duration::from_millis(160));

        player.set_speed(2.0).expect("change rate");

        assert_eq!(player.position(), Duration::from_millis(160));
        assert_eq!(player.timeline.rate, 2.0);
    }

    #[cfg(feature = "video")]
    #[test]
    fn real_output_cursor_rate_change_does_not_rescale_history() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut player = test_video_player();
        player.open(&opus_fixture()).expect("open fixture");
        for _ in 0..2 {
            player.append_silence_chunk_for_test();
        }
        assert_eq!(player.audio_queue_len(), 2);
        player.pause();

        player
            .set_real_output_position_for_test(Duration::from_millis(20))
            .expect("seek the real rodio cursor");

        let before = player
            .audio_reading()
            .expect("real output reading")
            .consumed;
        assert!(before > Duration::ZERO);

        player.set_speed(2.0).expect("rebase real output rate");
        let after = player
            .audio_reading()
            .expect("post-rate output reading")
            .consumed;
        assert_eq!(
            after, before,
            "the rate change must preserve media already consumed in this chunk"
        );

        player
            .set_real_output_position_for_test(Duration::from_millis(30))
            .expect("move the real rodio cursor at the new rate");
        let advanced = player
            .audio_reading()
            .expect("advanced post-rate output reading")
            .consumed;
        assert_eq!(
            advanced,
            before + Duration::from_millis(40),
            "only the 20ms post-rebase wall interval is added at 2x"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn playing_rate_change_applies_after_output_drain_without_jump() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut player = test_video_player();
        player.open(&opus_fixture()).expect("open fixture");
        for _ in 0..10 {
            player.append_silence_chunk_for_test();
        }
        player.play();
        let before = player
            .audio_reading()
            .expect("pre-rate output reading")
            .consumed;
        let position_before = player.position();

        player.set_speed(2.0).expect("defer playing rate change");
        assert_eq!(player.position(), position_before);
        assert_eq!(player.timeline.rate, 1.0);
        assert_eq!(
            player
                .audio_reading()
                .expect("pending-rate output reading")
                .rate,
            1.0
        );

        player.drain_audio_output_for_test();
        // Freeze the post-drain cursor at the appended high-water mark so the
        // manual clock and the audio reading describe one deterministic observation.
        let drained_at = player.audio_appended();
        player.set_virtual_audio_consumed(drained_at);
        player
            .advance_and_decode()
            .expect("advance applies the pending rate");
        let position = player.position();
        let reading = player.audio_reading().expect("applied-rate output reading");
        assert!(reading.consumed >= before);
        assert_eq!(reading.rate, 2.0);
        assert_eq!(player.timeline.rate, 2.0);
        let residual = position.abs_diff(reading.consumed);
        let frame_interval = fixture_frame_interval(&opus_fixture());
        assert!(
            residual <= frame_interval + reading.queued,
            "rate-transition residual {residual:?} exceeds frame interval {frame_interval:?} plus queue delay {:?}",
            reading.queued
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn leading_audio_is_excluded_before_first_video_presentation() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("leading-audio.mp4");
        #[allow(clippy::disallowed_methods)]
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-itsoffset",
                "1",
                "-i",
                "testsrc=duration=2:size=64x64:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:duration=2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(output.status.success());
        let common_origin =
            stream_start_time(&path, "audio").min(stream_start_time(&path, "video"));
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let poster = player.open(&path).expect("open leading-audio fixture");
        assert!(poster.presentation_time >= Duration::from_secs(1));
        assert_eq!(
            player
                .audio_reading()
                .expect("anchored audio reading")
                .consumed,
            poster.presentation_time
        );

        player.set_virtual_audio_consumed(poster.presentation_time);
        player.play();
        advance_with_refills(&mut player, &now);
        let retained_raw = player
            .first_retained_audio_source_ms()
            .expect("retained source timestamp");
        let retained_media = player
            .first_retained_audio_media_ms()
            .expect("retained normalized timestamp");
        assert!(retained_media >= poster.presentation_time);
        assert!(
            retained_media.abs_diff(retained_raw.saturating_sub(common_origin))
                <= Duration::from_millis(1)
        );
        assert!(player.position() >= poster.presentation_time);
    }

    #[cfg(feature = "video")]
    #[test]
    fn nonzero_av_origins_survive_normalized_seek() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = nonzero_av_origins_fixture(dir.path());
        let audio_start = stream_start_time(&path, "audio");
        let video_start = stream_start_time(&path, "video");
        assert!(audio_start > Duration::ZERO && video_start > Duration::ZERO);
        assert_ne!(
            audio_start, video_start,
            "the fixture must contain a real inter-stream offset"
        );
        let common_origin = audio_start.min(video_start);
        let frame_interval = fixture_frame_interval(&path);
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let poster = player.open(&path).expect("open nonzero A/V fixture");
        assert_eq!(
            poster.presentation_time,
            video_start.saturating_sub(common_origin)
        );

        player.set_virtual_audio_consumed(poster.presentation_time);
        player.play();
        advance_with_refills(&mut player, &now);
        let initial_raw = player
            .first_retained_audio_source_ms()
            .expect("initial retained source audio frame");
        let initial_media = player
            .first_retained_audio_media_ms()
            .expect("initial normalized audio frame");
        let initial_offset = audio_start.saturating_sub(common_origin);
        let rounding = Duration::from_millis(1);
        assert!(
            initial_media.abs_diff(initial_raw.saturating_sub(common_origin)) <= rounding,
            "initial raw/normalized timestamps use different origins"
        );
        assert!(
            initial_media.abs_diff(initial_offset) <= frame_interval,
            "initial normalized audio offset {initial_media:?} does not preserve {initial_offset:?}"
        );

        let sought = player
            .seek_and_decode(Duration::from_millis(500))
            .expect("normalized seek")
            .expect("sought frame");
        assert_eq!(sought.presentation_time, Duration::from_millis(500));
        player.set_virtual_audio_consumed(Duration::from_millis(500));
        player.play();
        advance_with_refills(&mut player, &now);

        let retained = player
            .first_retained_audio_source_ms()
            .expect("first retained source audio frame");
        let raw_seek_target = common_origin + Duration::from_millis(500);
        let expected = audio_start.max(raw_seek_target);
        // The retained cursor is stored in whole milliseconds; comparing it to
        // ffprobe's microsecond timestamp directly creates a false lower-bound
        // failure when AAC priming lands just above a millisecond boundary.
        let expected_ms = Duration::from_millis(
            u64::try_from(expected.as_millis()).expect("fixture timestamp fits u64"),
        );
        assert!(
            retained >= expected_ms,
            "retained source PTS {retained:?} precedes raw seek/audio start {expected_ms:?}"
        );
        assert!(
            retained.saturating_sub(expected_ms) <= frame_interval,
            "common-origin seek error exceeds the fixture frame interval: retained={retained:?}, expected={expected_ms:?}"
        );
        let retained_media = player
            .first_retained_audio_media_ms()
            .expect("post-seek normalized audio frame");
        assert!(
            retained_media.abs_diff(retained.saturating_sub(common_origin)) <= rounding,
            "seek changed the raw/normalized origin mapping"
        );
        assert!(
            retained_media.abs_diff(expected_ms.saturating_sub(common_origin)) <= frame_interval,
            "post-seek normalized timestamp lost the original A/V offset"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn midstream_audio_gap_preserves_source_timeline() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            timestamp_discontinuity_fixture(dir.path(), "midstream-gap.mkv", "0.1", "0.1", "+0.3");

        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1_000_000, Duration::from_secs(60), &now);
        let mut decoder =
            ffmpeg_impl::VideoDecoderInner::open(&path, None, Arc::new(AtomicBool::new(false)))
                .expect("open gap fixture");
        assert_eq!(
            decoder
                .pump_audio_until(
                    Duration::from_millis(600),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("pump gap fixture"),
            None
        );

        let covered = decoder.audio_covered_until().expect("covered audio time");
        assert!(
            covered >= Duration::from_millis(480),
            "mid-stream gap collapsed the source timeline: covered={covered:?}"
        );
        let samples = decoder
            .audio_appended_chunks()
            .expect("appended chunks")
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        const SAMPLES_PER_MS: usize = 96;
        let gap = samples
            .iter()
            .skip(150 * SAMPLES_PER_MS)
            .take(200 * SAMPLES_PER_MS)
            .collect::<Vec<_>>();
        assert_eq!(gap.len(), 200 * SAMPLES_PER_MS, "gap samples are present");
        assert!(
            gap.iter().all(|sample| **sample == 0.0),
            "the timestamp gap remains silent"
        );
        assert!(
            samples
                .iter()
                .skip(400 * SAMPLES_PER_MS)
                .any(|sample| *sample != 0.0),
            "the post-gap audible segment is retained"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn midstream_audio_overlap_does_not_extend_source_timeline() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = timestamp_discontinuity_fixture(
            dir.path(),
            "midstream-overlap.mkv",
            "0.2",
            "0.2",
            "-0.1",
        );
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let budget = manual_budget(1_000_000, Duration::from_secs(60), &now);
        let mut decoder =
            ffmpeg_impl::VideoDecoderInner::open(&path, None, Arc::new(AtomicBool::new(false)))
                .expect("open overlap fixture");
        assert_eq!(
            decoder
                .pump_audio_until(
                    Duration::from_millis(600),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("pump overlap fixture"),
            None
        );

        let covered = decoder.audio_covered_until().expect("covered audio time");
        assert!(
            (Duration::from_millis(250)..=Duration::from_millis(350)).contains(&covered),
            "overlapping samples extended or truncated the source timeline: covered={covered:?}"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn delayed_audio_start_preserves_silence_before_first_sample() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = nonzero_av_origins_fixture(dir.path());
        let audio_start = stream_start_time(&path, "audio");
        let video_start = stream_start_time(&path, "video");
        let initial_audio_offset = audio_start.saturating_sub(audio_start.min(video_start));
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let poster = player.open(&path).expect("open delayed-audio fixture");
        player.set_virtual_audio_consumed(poster.presentation_time);
        player.play();

        advance_with_refills(&mut player, &now);
        let samples = appended_samples(&player);
        assert!(!samples.is_empty(), "the initial pump appends output");
        assert!(
            samples.iter().all(|sample| *sample == 0.0),
            "audible samples cannot play before their normalized start {initial_audio_offset:?}"
        );
        assert!(player.audio_appended() >= Duration::from_millis(300));
        assert!(player.audio_appended() < initial_audio_offset);
        assert!(
            audio_covered_until(&player) <= Duration::from_millis(400),
            "the first pump exceeded its target by more than one append chunk: {:?}",
            audio_covered_until(&player)
        );

        *now.lock().expect("test clock lock") = start + Duration::from_millis(100);
        player.set_virtual_audio_consumed(poster.presentation_time + Duration::from_millis(100));
        advance_with_refills(&mut player, &now);
        assert!(
            appended_samples(&player)
                .iter()
                .all(|sample| *sample == 0.0),
            "the delayed stream remains silent through 100ms"
        );
        assert!(player.audio_appended() >= Duration::from_millis(400));
        assert!(audio_covered_until(&player) <= Duration::from_millis(500));
    }

    #[cfg(feature = "video")]
    #[test]
    fn delayed_audio_gap_retry_preserves_samples_without_duplicates() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = nonzero_av_origins_fixture(dir.path());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let budget = manual_budget(1, Duration::from_millis(10), &now);
        let control_budget = manual_budget(1_000_000, Duration::from_secs(60), &now);
        let mut decoder =
            ffmpeg_impl::VideoDecoderInner::open(&path, None, Arc::new(AtomicBool::new(false)))
                .expect("budgeted fixture opens");
        let mut control =
            ffmpeg_impl::VideoDecoderInner::open(&path, None, Arc::new(AtomicBool::new(false)))
                .expect("control fixture opens");

        let mut retries = 0;
        let mut completed = false;
        for step in 1..=512 {
            *now.lock().expect("test clock lock") = start + Duration::from_millis(10 * step);
            match decoder
                .pump_audio_until(
                    Duration::from_millis(300),
                    PlaybackAuthorization::Metered(budget.as_ref()),
                )
                .expect("gap retry is not a playback failure")
            {
                Some(delay) => {
                    assert_eq!(delay, Duration::from_millis(10));
                    retries += 1;
                }
                None => {
                    completed = true;
                    break;
                }
            }
        }
        assert!(completed, "gap did not resume after manual-clock refills");
        assert!(retries > 0, "the one-unit allowance forces gap retries");
        assert_eq!(
            control
                .pump_audio_until(
                    Duration::from_millis(300),
                    PlaybackAuthorization::Metered(control_budget.as_ref()),
                )
                .expect("control pump"),
            None
        );
        assert_eq!(decoder.audio_appended(), control.audio_appended());
        assert!(
            decoder.audio_covered_until().expect("covered gap time") <= Duration::from_millis(400)
        );
        assert_appended_samples_eq(&decoder, &control);
        assert!(
            decoder
                .audio_appended_chunks()
                .expect("budgeted chunks")
                .iter()
                .flatten()
                .all(|sample| *sample == 0.0),
            "retry duplicated audible samples into the initial silence"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn nopts_seek_before_first_pump_keeps_raw_zero_origin() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let video = dir.path().join("nopts.h264");
        let audio = dir.path().join("nopts.aac");
        #[allow(clippy::disallowed_methods)]
        let video_output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=64x64:rate=10",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "h264",
            ])
            .arg(&video)
            .output()
            .expect("video fixture generation runs");
        #[allow(clippy::disallowed_methods)]
        let audio_output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:duration=2",
                "-c:a",
                "aac",
                "-f",
                "adts",
            ])
            .arg(&audio)
            .output()
            .expect("audio fixture generation runs");
        assert!(video_output.status.success());
        assert!(audio_output.status.success());
        for path in [&video, &audio] {
            let metadata = ffprobe_streams(path);
            assert!(
                metadata["streams"][0]["start_time"].is_null(),
                "fixture must have NOPTS stream origin: {path:?}"
            );
        }

        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let open_permit = player
            .budget
            .admit(PlaybackWork::Open)
            .expect("admit elementary-stream open");
        player
            .open_inner(&video, Some(&audio), "NOPTS fixture", &open_permit)
            .expect("open elementary streams");
        player.seek(Duration::from_millis(500));
        player.set_virtual_audio_consumed(Duration::from_millis(500));
        player.play();
        advance_with_refills(&mut player, &now);

        let retained = player
            .first_retained_audio_source_ms()
            .expect("post-seek audio is not discarded by a late origin fallback");
        let target = Duration::from_millis(500);
        assert!(
            retained >= target,
            "retained={retained:?}, target={target:?}"
        );
        assert!(
            retained.saturating_sub(target) <= fixture_frame_interval(&video),
            "raw-zero origin moved the first retained sample: {retained:?}"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn two_stream_oracle_tracks_normal_starvation_and_transport_transitions() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let frame_interval = fixture_frame_interval(&opus_fixture());
        let poster = player.open(&opus_fixture()).expect("open fixture");
        let mut frames = Vec::new();
        record_frame(&mut frames, Some(poster));
        player.set_virtual_audio_consumed(Duration::ZERO);
        player.play();
        record_frame(&mut frames, advance_with_refills(&mut player, &now));

        // Wall and audio observations deliberately differ; the media timeline
        // follows the output observation rather than the wall-clock value.
        for expected_ms in [100, 200] {
            let expected = Duration::from_millis(expected_ms);
            *now.lock().expect("test clock lock") = start + expected + Duration::from_millis(37);
            player.set_virtual_audio_consumed(expected);
            let frame = advance_with_refills(&mut player, &now).expect("due frame");
            assert_eq!(frame.presentation_time, expected);
            let reading = player.audio_reading().expect("audio reading");
            assert_eq!(reading.consumed, expected);
            assert_eq!(player.position(), expected);
            assert_av_bound(&frame, &reading, frame_interval);
            record_frame(&mut frames, Some(frame));
        }

        // Drain the current output without ending the stream. Running time
        // advances, but the governing media timestamp must not.
        let starved_at = player.audio_appended();
        player.set_virtual_audio_consumed(starved_at);
        *now.lock().expect("test clock lock") += Duration::from_millis(100);
        let observed_at = *now.lock().expect("test clock lock");
        player.sync_timeline_at(observed_at);
        assert_eq!(player.position(), starved_at);
        *now.lock().expect("test clock lock") += Duration::from_millis(500);
        let observed_at = *now.lock().expect("test clock lock");
        player.sync_timeline_at(observed_at);
        assert_eq!(
            player.position(),
            starved_at,
            "starvation and backoff time cannot become catch-up debt"
        );

        record_frame(&mut frames, advance_with_refills(&mut player, &now));
        let reading = player.audio_reading().expect("recovered audio");
        assert!(!reading.finished);
        assert!(reading.queued_sources > 0 || !reading.queued.is_zero());
        assert_eq!(player.position(), starved_at);
        if let Some(frame) = frames.last() {
            assert!(*frame <= reading.consumed);
        }

        let paused_at = player.position();
        player.pause();
        *now.lock().expect("test clock lock") += Duration::from_millis(500);
        assert_eq!(player.position(), paused_at);
        assert!(advance_with_refills(&mut player, &now).is_none());

        player.play();
        *now.lock().expect("test clock lock") += Duration::from_millis(140);
        let resumed_at = paused_at + Duration::from_millis(60);
        player.set_virtual_audio_consumed(resumed_at);
        let frame = advance_with_refills(&mut player, &now);
        let reading = player.audio_reading().expect("resumed audio");
        assert_eq!(reading.consumed, resumed_at);
        assert_eq!(player.position(), resumed_at);
        if let Some(frame) = &frame {
            assert_av_bound(frame, &reading, frame_interval);
        }
        record_frame(&mut frames, frame);

        let before_rate = player.position();
        player.set_speed(2.0).expect("set two-stream rate");
        assert_eq!(player.position(), before_rate);
        *now.lock().expect("test clock lock") += Duration::from_millis(70);
        let rated_at = before_rate + Duration::from_millis(100);
        player.set_virtual_audio_consumed(rated_at);
        let frame = advance_with_refills(&mut player, &now);
        let reading = player.audio_reading().expect("rated audio");
        assert_eq!(reading.rate, 2.0);
        assert_eq!(reading.consumed, rated_at);
        assert_eq!(player.position(), rated_at);
        if let Some(frame) = &frame {
            assert_av_bound(frame, &reading, frame_interval);
        }
        record_frame(&mut frames, frame);

        let previous_generation = reading.generation;
        let sought = player
            .seek_and_decode(Duration::from_millis(500))
            .expect("authorized seek")
            .expect("sought frame");
        assert_eq!(sought.presentation_time, Duration::from_millis(500));
        let seek_reading = player.audio_reading().expect("seek audio");
        assert_eq!(seek_reading.consumed, Duration::from_millis(500));
        assert!(seek_reading.generation > previous_generation);
        assert!(
            !player.timeline.advancing,
            "a cleared audio queue cannot advance the timeline during seek decode"
        );
        frames.clear();
        record_frame(&mut frames, Some(sought));

        *now.lock().expect("test clock lock") += Duration::from_millis(80);
        let after_seek = Duration::from_millis(600);
        player.set_virtual_audio_consumed(after_seek);
        let frame = advance_with_refills(&mut player, &now).expect("post-seek frame");
        assert_eq!(frame.presentation_time, after_seek);
        let reading = player.audio_reading().expect("post-seek audio");
        assert_eq!(reading.consumed, after_seek);
        assert_eq!(reading.generation, seek_reading.generation);
        assert_av_bound(&frame, &reading, frame_interval);
        record_frame(&mut frames, Some(frame));
    }

    #[cfg(feature = "video")]
    #[test]
    fn two_stream_oracle_distinguishes_complete_drain_from_starvation() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("short-audio-long-video.mp4");
        #[allow(clippy::disallowed_methods)]
        let output = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=64x64:rate=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=1000:duration=0.4",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
            ])
            .arg(&path)
            .output()
            .expect("ffmpeg CLI runs");
        assert!(
            output.status.success(),
            "fixture generation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let mut player = manual_video_player(1_000_000, Duration::from_secs(60), &now);
        let frame_interval = fixture_frame_interval(&path);
        let poster = player.open(&path).expect("open tail fixture");
        let duration = player.duration();
        let mut frames = Vec::new();
        record_frame(&mut frames, Some(poster));
        player.set_virtual_audio_consumed(Duration::ZERO);
        player.play();

        let mut drained = None;
        let mut tail_frames = 0;
        for step in 1..=25_u64 {
            let expected_media = Duration::from_millis(100 * step);
            *now.lock().expect("test clock lock") = start + expected_media;
            player.set_virtual_audio_consumed(expected_media);
            let frame = advance_with_refills(&mut player, &now);
            let reading = player.audio_reading().expect("tail audio reading");
            if reading.finished {
                let (drain_step, final_audio) = *drained.get_or_insert((step, reading.consumed));
                let expected =
                    (final_audio + Duration::from_millis(100 * (step - drain_step))).min(duration);
                assert_eq!(
                    player.position(),
                    expected,
                    "complete drain uses one rebased running-time tail"
                );
                assert!(final_audio < duration);
                if let Some(frame) = &frame {
                    let residual = frame.presentation_time.abs_diff(expected);
                    assert!(
                        residual <= frame_interval + reading.queued,
                        "tail A/V residual {residual:?} exceeds fixture frame interval {frame_interval:?} plus measured queue delay {:?}; frame={:?}, expected={expected:?}, step={step}, drained={drained:?}, reading={reading:?}",
                        reading.queued,
                        frame.presentation_time,
                    );
                    tail_frames += 1;
                }
            } else if let Some(frame) = &frame {
                assert_av_bound(frame, &reading, frame_interval);
            }
            record_frame(&mut frames, frame);
            if player.state() == PlaybackState::Finished {
                break;
            }
        }

        assert!(drained.is_some(), "fixture reaches complete audio drain");
        assert!(tail_frames > 0, "video continues after the audio drain");
        assert_eq!(player.state(), PlaybackState::Finished);
        assert_eq!(player.position(), duration);
    }

    #[cfg(feature = "video")]
    #[test]
    fn budget_retry_freezes_two_streams_and_never_reemits_frames() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = Arc::new(std::sync::Mutex::new(Instant::now()));
        let mut player = manual_video_player(1, Duration::from_millis(10), &now);
        let frame_interval = fixture_frame_interval(&opus_fixture());
        let poster = player.open(&opus_fixture()).expect("open fixture");
        let mut frames = Vec::new();
        record_frame(&mut frames, Some(poster));
        player.set_virtual_audio_consumed(Duration::ZERO);
        *now.lock().expect("test clock lock") += Duration::from_millis(10);
        player.play();

        let mut retries = 0;
        for _ in 0..512 {
            match player.advance_and_decode().expect("initial retry") {
                PlaybackAdvance::RetryAfter(delay) => {
                    retries += 1;
                    assert!(player.budget_paused);
                    if retries == 1 {
                        *now.lock().expect("test clock lock") += Duration::from_millis(10);
                        player.play();
                        assert!(
                            player.budget_paused,
                            "duplicate Play cannot restart output during backoff"
                        );
                    }
                    assert_eq!(player.position(), Duration::ZERO);
                    *now.lock().expect("test clock lock") += delay;
                }
                PlaybackAdvance::Decoded(frame) => {
                    assert!(!player.budget_paused);
                    record_frame(&mut frames, frame);
                    break;
                }
            }
        }
        assert!(retries > 0, "the one-unit allowance forces retries");
        assert!(
            retries < 512 && !player.budget_paused,
            "initial tick did not complete: retries={retries} reading={:?} timeline={:?}",
            player.audio_reading(),
            player.timeline
        );

        *now.lock().expect("test clock lock") += Duration::from_millis(100);
        player.set_virtual_audio_consumed(Duration::from_millis(100));
        let mut delivered = None;
        for _ in 0..512 {
            match player.advance_and_decode().expect("recovery retry") {
                PlaybackAdvance::RetryAfter(delay) => {
                    assert!(player.budget_paused);
                    assert_eq!(
                        player.position(),
                        Duration::from_millis(100),
                        "reading={:?} timeline={:?}",
                        player.audio_reading(),
                        player.timeline
                    );
                    *now.lock().expect("test clock lock") += delay;
                }
                PlaybackAdvance::Decoded(frame) => {
                    assert!(!player.budget_paused);
                    if frame.is_some() {
                        delivered = frame;
                        break;
                    }
                }
            }
        }
        let frame = delivered.expect("100ms frame recovers after refill");
        assert_eq!(frame.presentation_time, Duration::from_millis(100));
        let reading = player.audio_reading().expect("recovered audio");
        assert_eq!(reading.consumed, Duration::from_millis(100));
        assert_av_bound(&frame, &reading, frame_interval);
        record_frame(&mut frames, Some(frame));

        *now.lock().expect("test clock lock") += Duration::from_millis(10);
        let duplicate = advance_with_refills(&mut player, &now);
        assert!(
            duplicate.is_none(),
            "refill emitted the recovered frame a second time"
        );
        let later_duplicate = advance_with_refills(&mut player, &now);
        assert!(
            later_duplicate.is_none(),
            "a later observation must not emit the recovered frame either"
        );
        assert_eq!(frames, vec![Duration::ZERO, Duration::from_millis(100)]);
    }

    /// Real-output smoke test: the default device consumes appended samples.
    /// Deterministic manual-clock tests, not this wall-clock wait, own the A/V
    /// synchronization oracle.
    #[cfg(feature = "video")]
    #[test]
    fn audio_output_cursor_advances_on_default_device() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let budget = Arc::new(
            PlaybackBudget::new(PlaybackBudgetConfig {
                cap: 1_000_000,
                window: Duration::from_secs(60),
                open_cost: 1,
                seek_cost: 1,
            })
            .expect("real-output test budget"),
        );
        let mut player = VideoPlayer::with_clocks(budget, Instant::now);
        player.open(&opus_fixture()).expect("open");
        player.play();
        player.seek(Duration::from_secs(1));
        for _ in 0..30 {
            player.advance_and_decode().expect("advance");
        }
        assert!(player.position() >= Duration::from_secs(1));
        assert!(player.has_audio());
        assert!(player.audio_appended() > Duration::ZERO);

        let initial = player
            .audio_reading()
            .expect("initial real-output reading")
            .consumed;
        let mut consumed = initial;
        // Headless CI runners running parallel test suites can take >500ms for
        // the ALSA null output thread to schedule and consume the first block.
        let deadline = Instant::now() + Duration::from_secs(2);
        while consumed <= initial && Instant::now() < deadline {
            player
                .advance_and_decode()
                .expect("advance while the output device consumes samples");
            std::thread::sleep(Duration::from_millis(10));
            consumed = player
                .audio_reading()
                .expect("real-output reading")
                .consumed;
        }
        assert!(
            consumed > initial,
            "the default output device did not consume appended samples"
        );
        player.pause();
        assert_ne!(player.state(), PlaybackState::Playing);
    }

    /// expect: Packet exhaustion finishes playback even when duration metadata
    /// is unavailable, and later ticks remain quiet.
    /// [P1] Motivating: completed media never becomes an unbounded error loop.
    /// pre: a playable source is positioned near its final packets.
    /// post: state becomes Finished without an error from repeated advances.
    /// [P9] Constraining: terminal feedback must reduce, not reinforce, polling.
    #[cfg(feature = "video")]
    #[test]
    fn packet_exhaustion_finishes_unknown_duration_playback_once() {
        let path = playback_fixture();
        let mut player = test_video_player();
        player.open(&path).expect("open");
        let actual_duration = player.duration();
        player.duration = Duration::ZERO;
        player.seek(actual_duration.saturating_sub(Duration::from_millis(100)));
        player.play();

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while player.state() != PlaybackState::Finished && std::time::Instant::now() < deadline {
            player
                .advance_and_decode()
                .expect("normal end-of-stream is not a decode failure");
            std::thread::sleep(Duration::from_millis(10));
        }

        assert_eq!(
            player.state(),
            PlaybackState::Finished,
            "position={:?}, queued_audio_sources={}",
            player.position(),
            player.audio_queue_len()
        );
        for _ in 0..3 {
            assert!(
                player
                    .advance_and_decode()
                    .expect("finished playback stays quiet")
                    .into_frame()
                    .is_none()
            );
        }

        player.seek(Duration::from_millis(500));
        assert_eq!(
            player.state(),
            PlaybackState::Paused,
            "seeking after EOF clears the terminal state"
        );
        player.play();
        assert!(player.position() >= Duration::from_millis(500));
        assert!(
            player
                .advance_and_decode()
                .expect("decode after terminal seek")
                .into_frame()
                .is_some(),
            "seeking after EOF makes frames decodable again"
        );
    }

    /// End-to-end streaming against the live source the requirement names:
    /// resolve the platform URL to its DASH pair, open both inputs, decode
    /// video, and queue audio. `#[ignore]`d because it needs network and
    /// live YouTube URLs (which expire); run explicitly with
    /// `cargo test -p hkask-media-widget -- --ignored`.
    #[cfg(feature = "video")]
    #[test]
    #[ignore = "requires network + live YouTube stream URLs"]
    fn streams_youtube_video_with_audio_end_to_end() {
        let url = "https://www.youtube.com/watch?v=4ec0lSd7qH4";
        let stream_urls = smol::block_on(async {
            crate::streaming::resolve_stream_urls_with_height(
                url,
                crate::streaming::DEFAULT_STREAM_MAX_HEIGHT,
            )
            .await
        })
        .expect("resolve");
        assert!(
            stream_urls.audio.is_some(),
            "DASH source must resolve a separate audio URL — a video-only URL would play silent"
        );

        let mut player = test_video_player();
        player
            .open_stream(&stream_urls.video, stream_urls.audio.as_deref())
            .expect("open both inputs");
        assert!(player.has_audio(), "audio pipeline must be live");
        player.play();
        let frame = player
            .advance_and_decode()
            .expect("advance")
            .into_frame()
            .expect("first frame decodes from the stream");
        assert!(frame.width > 0 && frame.height > 0);
        // The shared timeline advances with REAL consumed audio — instant
        // ticks do not manufacture media time.
        // Give rodio real time to consume, then pump and assert.
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..3 {
            player.advance_and_decode().expect("advance");
        }
        // position follows the consumed-output cursor while audio is live —
        // advancing position IS the proof that streamed audio flowed
        // to the output. (Queue length is the wrong oracle: a healthy player
        // consumes the queue, so it is routinely empty during playback.)
        assert!(
            player.position() > Duration::from_millis(50),
            "the shared timeline must advance with consumed streamed audio"
        );
    }

    #[cfg(feature = "video")]
    #[test]
    fn cursor_sample_retries_a_chunk_transition() {
        let mut lengths = std::collections::VecDeque::from([2, 1, 1, 1]);
        let mut positions =
            std::collections::VecDeque::from([Duration::from_millis(90), Duration::ZERO]);
        let sample = ffmpeg_impl::stable_cursor_sample(
            || lengths.pop_front().expect("scripted queue length"),
            || positions.pop_front().expect("scripted cursor position"),
        );
        assert_eq!(sample, Some((1, Duration::ZERO)));
    }

    #[cfg(feature = "video")]
    #[test]
    fn cursor_sample_rejects_a_permanently_unstable_queue() {
        let mut lengths = std::collections::VecDeque::from([2, 1, 2, 1, 2, 1]);
        let mut positions = std::collections::VecDeque::from([
            Duration::from_millis(90),
            Duration::ZERO,
            Duration::from_millis(10),
        ]);
        let sample = ffmpeg_impl::stable_cursor_sample(
            || lengths.pop_front().expect("scripted queue length"),
            || positions.pop_front().expect("scripted cursor position"),
        );
        assert_eq!(sample, None);
    }

    #[cfg(feature = "video")]
    #[test]
    fn audio_clock_preserves_completed_time_across_rate_rebase() {
        let clock = ffmpeg_impl::AudioClock::default();
        clock.push(Duration::from_millis(100));
        clock.push(Duration::from_millis(100));

        // One completed 100ms chunk plus 20ms in the current chunk.
        let before = clock.consumed(1, Duration::from_millis(20));
        assert_eq!(before, Duration::from_millis(120));
        // At 2x the same 20ms of chunk media is a 10ms wall position.
        assert_eq!(
            clock.consumed(1, media_elapsed(Duration::from_millis(10), 2.0)),
            before
        );
        // A later 30ms wall position is 60ms of current-chunk media.
        assert_eq!(
            clock.consumed(1, media_elapsed(Duration::from_millis(30), 2.0)),
            Duration::from_millis(160)
        );
    }

    /// expect: completed chunks collapse into one accumulator; only the live
    /// queue retains per-chunk durations, so a long playback does not keep
    /// an ever-growing history.
    #[cfg(feature = "video")]
    #[test]
    fn audio_clock_keeps_completed_time_without_a_chunk_history() {
        let clock = ffmpeg_impl::AudioClock::default();
        clock.push(Duration::from_secs(1));
        clock.push(Duration::from_secs(2));
        clock.push(Duration::from_secs(3));

        // The player still has one source queued: the first two are done.
        assert_eq!(
            clock.consumed(1, Duration::from_millis(500)),
            Duration::from_millis(3500)
        );
        assert_eq!(clock.queued_len(), 1);
        assert_eq!(clock.appended_total(), Duration::from_secs(6));

        // The queue drains; every chunk is now in the accumulator.
        assert_eq!(clock.consumed(0, Duration::ZERO), Duration::from_secs(6));
        assert_eq!(clock.queued_len(), 0);
        assert_eq!(clock.appended_total(), Duration::from_secs(6));

        clock.clear();
        assert_eq!(clock.consumed(0, Duration::ZERO), Duration::ZERO);
        assert_eq!(clock.appended_total(), Duration::ZERO);
    }
}
