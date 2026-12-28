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
use std::sync::atomic::AtomicBool;
#[cfg(test)]
use std::sync::atomic::Ordering;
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

mod playback_budget;
#[cfg(test)]
pub(crate) use playback_budget::PlaybackBudgetConfig;
use playback_budget::PlaybackClock;
#[cfg(feature = "video")]
use playback_budget::{PlaybackAuthorization, charge_inner};
pub(crate) use playback_budget::{
    PlaybackBudget, PlaybackBudgetError, PlaybackPermit, PlaybackWork,
};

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

mod worker;
#[cfg(feature = "bench-support")]
pub use worker::VideoDeliveryStats;
#[cfg(test)]
use worker::{
    AdmittedVideoCommand, COMMAND_QUEUE_LIMIT, LatestFrameMailbox, PendingPublication,
    VideoCommand, VideoSnapshot, VideoWorker, VideoWorkerCommand, VideoWorkerEvent, WorkerControl,
    run_video_worker,
};
pub(crate) use worker::{VideoPlaybackEvent, WidgetVideoPlayer};

#[cfg(feature = "video")]
mod ffmpeg_impl;

#[cfg(feature = "video")]
use ffmpeg_impl::VideoDecoderInner;

// A vendored build that does not enable `video` compiles the stub decoder —
// every `open()` then fails with "video decode is not enabled" while FFmpeg
// is still compiled in (wasted build time, silently broken playback). This
// shipped once: `vendored` listed the ffmpeg deps but not `video`.
#[cfg(all(feature = "vendored", not(feature = "video")))]
compile_error!("the `vendored` feature must enable `video` (see [features] in Cargo.toml)");

#[cfg(test)]
pub(crate) mod tests;
