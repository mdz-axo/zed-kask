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
use std::time::Duration;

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
enum DecodeOutcome {
    Frame(DecodedFrame),
    Pending,
    EndOfStream,
}

/// How far ahead of the playback clock audio is queued. Rodio consumes at
/// real time; a small lead absorbs demux jitter without growing unbounded.
const AUDIO_LEAD: Duration = Duration::from_millis(300);
/// Decode polling needs headroom beneath both 30/60 fps source deadlines and
/// decoder work. Source PTS, not this cadence, decides when a frame is due.
const DECODE_POLL_INTERVAL: Duration = Duration::from_millis(4);
/// Foreground observation follows GPUI's 120 Hz frame cadence; rendering still
/// occurs only when the worker publishes a new source frame or state change.
pub(crate) const DISPLAY_POLL_INTERVAL: Duration = Duration::from_millis(8);

pub struct VideoPlayer {
    state: PlaybackState,
    /// The playback clock base: the position at the last transition or
    /// worker-tick rebase. While Playing WITH audio, position is the lower of
    /// the consumed-audio and wall-time candidates; each worker tick commits
    /// that lower candidate and resets both anchors. This preserves the
    /// starvation freeze without letting a fast virtual sink outrun wall time.
    /// Without audio, position = base + wall time since `playing_since`.
    position_at_play: Duration,
    /// The wall candidate's lead over reported media position at the last
    /// rebase. This is the independent wall base preserved across audio-bound
    /// ticks, so resetting `playing_since` cannot discard starvation time.
    wall_debt: Duration,
    /// Consumed-audio time captured at the last transition or worker-tick
    /// rebase — the zero point for the audio candidate.
    #[cfg(feature = "video")]
    audio_consumed_at_play: Option<Duration>,
    /// Latched when the audio stream has truly ended (decoder EOF and the
    /// output queue drained) while video remains: the audio candidate is
    /// frozen at the final audio position, so the tail runs on the wall
    /// candidate rebased from there. Temporary queue starvation never
    /// latches — the lower-candidate freeze is the desync protection.
    #[cfg(feature = "video")]
    audio_tail_wall_clock: bool,
    playing_since: Option<std::time::Instant>,
    /// Playback rate: forwarded to the audio output and applied to both the
    /// consumed-audio and wall-time candidate equations.
    speed: f32,
    duration: Duration,
    #[cfg(feature = "video")]
    decoder: Option<VideoDecoderInner>,
    /// Set by the widget to abort a blocking FFmpeg open/read in the worker.
    #[cfg(feature = "video")]
    cancel: Arc<AtomicBool>,
}

impl VideoPlayer {
    /// Create a new video player.
    pub fn new() -> Self {
        Self {
            state: PlaybackState::Stopped,
            playing_since: None,
            position_at_play: Duration::ZERO,
            wall_debt: Duration::ZERO,
            speed: 1.0,
            #[cfg(feature = "video")]
            audio_consumed_at_play: None,
            #[cfg(feature = "video")]
            audio_tail_wall_clock: false,
            duration: Duration::ZERO,
            #[cfg(feature = "video")]
            decoder: None,
            #[cfg(feature = "video")]
            cancel: Arc::new(AtomicBool::new(false)),
        }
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
    pub fn open(&mut self, path: &Path) -> anyhow::Result<DecodedFrame> {
        self.open_inner(path, None, "video source")
    }

    /// Open a remote stream for playback. `video_url` is the direct media
    /// URL (FFmpeg's http/https handlers stream it); `audio_url` carries the
    /// separate audio-only URL for DASH sources — `None` means the video URL
    /// already contains audio (progressive format or direct file).
    pub fn open_stream(
        &mut self,
        video_url: &str,
        audio_url: Option<&str>,
    ) -> anyhow::Result<DecodedFrame> {
        self.open_inner(
            Path::new(video_url),
            audio_url.map(Path::new),
            "video stream",
        )
    }

    fn open_inner(
        &mut self,
        video_path: &Path,
        audio_path: Option<&Path>,
        kind_label: &str,
    ) -> anyhow::Result<DecodedFrame> {
        #[cfg(feature = "video")]
        {
            let mut decoder = VideoDecoderInner::open(video_path, audio_path, self.cancel.clone())?;
            let first_frame = match decoder.decode_frame_at(Duration::ZERO)? {
                DecodeOutcome::Frame(frame) => frame,
                DecodeOutcome::Pending => {
                    return Err(anyhow::anyhow!("{kind_label} produced no initial frame"));
                }
                DecodeOutcome::EndOfStream => {
                    return Err(anyhow::anyhow!("{kind_label} ended before its first frame"));
                }
            };
            self.duration = decoder.duration();
            self.decoder = Some(decoder);
            self.state = PlaybackState::Stopped;
            self.playing_since = None;
            self.position_at_play = Duration::ZERO;
            self.wall_debt = Duration::ZERO;
            self.audio_tail_wall_clock = false;
            Ok(first_frame)
        }
        #[cfg(not(feature = "video"))]
        {
            let _ = (video_path, audio_path, kind_label);
            Err(anyhow::anyhow!(
                "video decode is not enabled — rebuild with \
                 --features hkask-media-widget/video (system FFmpeg) or \
                 --features hkask-media-widget/vendored (compiled FFmpeg)"
            ))
        }
    }

    /// Whether the opened source carries an audio pipeline.
    #[cfg(test)]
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
    #[cfg(test)]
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

    /// Total appended audio time — chunks that reached the output player,
    /// consumed or not. The drain-proof form of `audio_queue_len`: an
    /// instantaneous queue length races the output device's drain speed
    /// (a CI virtual device drains the queue between ticks; a real device
    /// drains at 1x), while the appended total only grows.
    #[cfg(test)]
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

    /// Start playback. Transitions from any state (including Stopped after
    /// `open`) to Playing — video clock and audio output together. The
    /// clock rebases to the current position; live audio and wall time then
    /// form the two candidates.
    pub fn play(&mut self) {
        if self.state == PlaybackState::Finished {
            self.position_at_play = Duration::ZERO;
            #[cfg(feature = "video")]
            {
                self.audio_tail_wall_clock = false;
                if let Some(decoder) = &mut self.decoder {
                    decoder.reset_after_seek(Duration::ZERO, false);
                }
            }
        }
        self.playing_since = Some(std::time::Instant::now());
        self.wall_debt = Duration::ZERO;
        #[cfg(feature = "video")]
        {
            self.audio_consumed_at_play = self
                .decoder
                .as_ref()
                .and_then(VideoDecoderInner::audio_consumed);
        }
        self.state = PlaybackState::Playing;
        #[cfg(feature = "video")]
        {
            if let Some(decoder) = &mut self.decoder {
                decoder.resume_audio();
            }
        }
    }

    /// Pause playback. Freezes the playback clock and the audio output
    /// together.
    pub fn pause(&mut self) {
        if self.state == PlaybackState::Playing {
            self.position_at_play = self.position();
            self.wall_debt = Duration::ZERO;
            self.playing_since = None;
            self.state = PlaybackState::Paused;
            #[cfg(feature = "video")]
            {
                if let Some(decoder) = &mut self.decoder {
                    decoder.pause_audio();
                }
            }
        }
    }

    /// Stop playback and reset position.
    pub fn stop(&mut self) {
        self.state = PlaybackState::Stopped;
        self.playing_since = None;
        self.position_at_play = Duration::ZERO;
        self.wall_debt = Duration::ZERO;
        #[cfg(feature = "video")]
        {
            self.audio_tail_wall_clock = false;
            if let Some(decoder) = &mut self.decoder {
                decoder.reset_after_seek(Duration::ZERO, false);
            }
        }
    }

    /// Set the playback rate. Rebases the clock first so the position is
    /// continuous across the change (the wall arm would otherwise re-scale
    /// its whole elapsed history), then forwards the rate to the audio
    /// output; both candidates advance at the new rate. The rate persists
    /// across pause/seek; only a fresh open resets it.
    pub fn set_speed(&mut self, rate: f32) {
        self.position_at_play = self.position();
        self.wall_debt = Duration::ZERO;
        self.speed = rate;
        if self.state == PlaybackState::Playing {
            self.playing_since = Some(std::time::Instant::now());
        }
        #[cfg(feature = "video")]
        {
            if let Some(decoder) = &mut self.decoder {
                decoder.set_speed(rate);
            }
            // `position()` just folded the consumed-audio delta into
            // `position_at_play`. Re-anchor the audio zero point AFTER the
            // rate change: `audio_consumed()` converts the current chunk's
            // wall position with the new rate, so sampling the anchor under
            // the old rate would add the elapsed audio a second time.
            self.audio_consumed_at_play = self
                .decoder
                .as_ref()
                .and_then(VideoDecoderInner::audio_consumed);
        }
    }

    /// Seek to a position. Rebases the clock and resets both streams; the
    /// audio queue is cleared so consumed audio restarts from zero — both
    /// candidates rebase to the seek target. Audio resumes when
    /// the player was already Playing because rodio's `clear()` leaves its
    /// player paused.
    pub fn seek(&mut self, position: Duration) {
        if self.state == PlaybackState::Finished {
            self.state = PlaybackState::Paused;
        }
        self.position_at_play = position;
        self.wall_debt = Duration::ZERO;
        if self.playing_since.is_some() {
            self.playing_since = Some(std::time::Instant::now());
        }
        #[cfg(feature = "video")]
        {
            let resume_audio = self.state == PlaybackState::Playing;
            if let Some(decoder) = &mut self.decoder {
                decoder.reset_after_seek(position, resume_audio);
            }
            // The queue was cleared — consumed audio restarts from zero, so the
            // audio candidate is live again for the new position.
            self.audio_consumed_at_play = Some(Duration::ZERO);
            self.audio_tail_wall_clock = false;
        }
    }

    /// Seek and decode the sought frame without changing whether playback is
    /// active. Used by the worker so paused scrubbing has immediate feedback.
    fn seek_and_decode(&mut self, position: Duration) -> anyhow::Result<Option<DecodedFrame>> {
        self.seek(position);
        #[cfg(feature = "video")]
        {
            if let Some(decoder) = &mut self.decoder {
                return match decoder.decode_frame_at(position)? {
                    DecodeOutcome::Frame(frame) => Ok(Some(frame)),
                    DecodeOutcome::Pending | DecodeOutcome::EndOfStream => Ok(None),
                };
            }
        }
        Ok(None)
    }

    /// Wall-clock candidate at `now`, using the base-plus-elapsed-rate
    /// equation published by FFmpeg ffplay and Chromium TimeDeltaInterpolator.
    fn wall_position_at(&self, now: std::time::Instant) -> Duration {
        match self.playing_since {
            Some(since) => {
                self.position_at_play
                    + self.wall_debt
                    + media_elapsed(now.duration_since(since), self.speed)
            }
            None => self.position_at_play,
        }
    }

    /// One consumed-audio candidate and the exact counter sample behind it.
    #[cfg(feature = "video")]
    fn live_audio_reading(&self) -> Option<(Duration, Duration)> {
        if self.state != PlaybackState::Playing || self.audio_tail_wall_clock {
            return None;
        }
        let anchor = self.audio_consumed_at_play?;
        let consumed = self
            .decoder
            .as_ref()
            .and_then(VideoDecoderInner::audio_consumed)?;
        let candidate = self.position_at_play + consumed.saturating_sub(anchor);
        Some((candidate, consumed))
    }

    /// Read the device clocks and commit one bounded step.
    fn rebase_clock_at(&mut self, now: std::time::Instant) {
        #[cfg(feature = "video")]
        let reading = self.live_audio_reading();
        #[cfg(not(feature = "video"))]
        let reading = None;
        self.rebase_clock_reading_at(now, reading);
    }

    /// Commit one bounded clock step and re-anchor both clocks.
    ///
    /// Reference pattern: FFmpeg ffplay's `set_clock_at` stores media PTS and
    /// wall time; Chromium's `TimeDeltaInterpolator` evaluates
    /// `lower_bound + elapsed * playback_rate`; GStreamer keeps stream time
    /// distinct from running time. The lower-candidate bound is local to this
    /// player: it stops a fast virtual audio sink from outrunning wall time.
    /// `wall_debt` retains the wall candidate's lead across audio-bound ticks
    /// instead of discarding it when the anchors reset.
    /// Research run 59404b9896f029c1:
    /// - <https://raw.githubusercontent.com/FFmpeg/FFmpeg/master/fftools/ffplay.c>
    /// - <https://chromium.googlesource.com/chromium/src/+/HEAD/media/base/time_delta_interpolator.cc>
    /// - <https://gstreamer.freedesktop.org/documentation/additional/design/synchronisation.html>
    fn rebase_clock_reading_at(
        &mut self,
        now: std::time::Instant,
        reading: Option<(Duration, Duration)>,
    ) {
        let wall_position = self.wall_position_at(now);
        #[cfg(feature = "video")]
        let position = match reading {
            Some((audio_position, _)) => audio_position.min(wall_position),
            None => wall_position,
        };
        #[cfg(not(feature = "video"))]
        let position = wall_position;
        #[cfg(not(feature = "video"))]
        let _ = reading;
        self.wall_debt = wall_position.saturating_sub(position);
        self.position_at_play = position;
        self.playing_since = Some(now);
        #[cfg(feature = "video")]
        {
            self.audio_consumed_at_play = reading.map(|(_, consumed)| consumed);
        }
    }

    /// Get the current playback position. With live audio this is the lower of
    /// the consumed-audio and wall-time candidates; other states use the wall
    /// candidate. Worker ticks commit that lower candidate and reset anchors.
    #[must_use]
    pub fn position(&self) -> Duration {
        let wall_position = self.wall_position_at(std::time::Instant::now());
        #[cfg(feature = "video")]
        if let Some((audio_position, _)) = self.live_audio_reading() {
            return audio_position.min(wall_position);
        }
        wall_position
    }

    /// If the audio stream has truly ended (decoder EOF and the output queue
    /// drained) while the video tail remains, latch the wall-clock fallback:
    /// rebase at the bounded position and let wall time carry the tail.
    /// Temporary starvation keeps the audio-candidate freeze.
    #[cfg(feature = "video")]
    fn latch_audio_tail_wall_clock(&mut self) {
        if self.audio_tail_wall_clock || self.state != PlaybackState::Playing {
            return;
        }
        let audio_finished = self
            .decoder
            .as_ref()
            .is_some_and(VideoDecoderInner::audio_finished);
        if !audio_finished {
            return;
        }
        self.position_at_play = self.position();
        self.wall_debt = Duration::ZERO;
        self.playing_since = Some(std::time::Instant::now());
        self.audio_tail_wall_clock = true;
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

    /// Decode the video frame for the current master-clock position and
    /// queue audio ahead of it.
    ///
    /// Called by the dedicated playback worker while playing. Source PTS and
    /// the lower-candidate clock decide when a frame is due; polling cadence
    /// does not advance media time.
    pub fn advance_and_decode(&mut self) -> anyhow::Result<Option<DecodedFrame>> {
        if self.state != PlaybackState::Playing {
            return Ok(None);
        }

        // Audio may have ended since the previous tick; switch the tail to
        // the rebased wall clock, then commit one bounded step before reading
        // the position.
        #[cfg(feature = "video")]
        self.latch_audio_tail_wall_clock();
        self.rebase_clock_at(std::time::Instant::now());

        #[cfg(feature = "video")]
        let position = self.position();

        #[cfg(feature = "video")]
        {
            if let Some(decoder) = &mut self.decoder {
                decoder.pump_audio_until(position + AUDIO_LEAD)?;
                let outcome = if decoder.video_finished() {
                    DecodeOutcome::EndOfStream
                } else {
                    decoder.decode_frame_at(position)?
                };
                if matches!(outcome, DecodeOutcome::EndOfStream) && decoder.presentation_finished()
                {
                    self.position_at_play = if self.duration > Duration::ZERO {
                        self.duration
                    } else {
                        position
                    };
                    self.wall_debt = Duration::ZERO;
                    self.playing_since = None;
                    self.state = PlaybackState::Finished;
                    decoder.pause_audio();
                    return Ok(None);
                }
                return match outcome {
                    DecodeOutcome::Frame(frame) => Ok(Some(frame)),
                    DecodeOutcome::Pending | DecodeOutcome::EndOfStream => Ok(None),
                };
            }
        }

        Ok(None)
    }
}

impl Default for VideoPlayer {
    fn default() -> Self {
        Self::new()
    }
}

/// Non-blocking widget adapter. A dedicated thread owns the FFmpeg/rodio
/// engine; GPUI sends controls and drains already-produced updates.
pub(crate) struct WidgetVideoPlayer {
    commands: std::sync::mpsc::Sender<VideoCommand>,
    events: std::sync::mpsc::Receiver<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    state: PlaybackState,
    position: Duration,
    duration: Duration,
    pending_error: Option<String>,
    generation: u64,
    last_sequence: u64,
    worker_disconnected_reported: bool,
    /// Set before a command that must interrupt a blocking FFmpeg open/read
    /// in the worker; the worker clears it when it handles the command.
    cancel: Arc<AtomicBool>,
}

pub(crate) struct WidgetVideoPoll {
    pub frame: Option<DecodedFrame>,
    pub events: Vec<VideoPlaybackEvent>,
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

#[derive(Clone, Copy)]
struct VideoSnapshot {
    state: PlaybackState,
    position: Duration,
    duration: Duration,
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
    pub fn new() -> anyhow::Result<Self> {
        let (command_tx, command_rx) = std::sync::mpsc::channel();
        let (event_tx, event_rx) = std::sync::mpsc::channel();
        let frames = LatestFrameMailbox::default();
        let worker_frames = frames.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("hkask-video-playback".to_string())
            .spawn(move || run_video_worker(command_rx, event_tx, worker_frames, worker_cancel))
            .map_err(|error| anyhow::anyhow!("failed to start video playback worker: {error}"))?;
        Ok(Self {
            commands: command_tx,
            events: event_rx,
            frames,
            state: PlaybackState::Stopped,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            pending_error: None,
            generation: 0,
            last_sequence: 0,
            worker_disconnected_reported: false,
            cancel,
        })
    }

    pub fn open(&mut self, path: &Path) {
        let generation = self.begin_generation();
        self.reset_for_open();
        self.cancel.store(true, Ordering::Relaxed);
        self.send(VideoCommand::OpenLocal {
            path: path.to_path_buf(),
            generation,
        });
    }

    pub fn open_stream(&mut self, video_url: &str, audio_url: Option<&str>) {
        let generation = self.begin_generation();
        self.reset_for_open();
        self.cancel.store(true, Ordering::Relaxed);
        self.send(VideoCommand::OpenStream {
            video_url: video_url.to_string(),
            audio_url: audio_url.map(str::to_string),
            generation,
        });
    }

    pub fn play(&mut self) {
        self.state = PlaybackState::Playing;
        self.send(VideoCommand::Play);
    }

    pub fn pause(&mut self) {
        self.state = PlaybackState::Paused;
        self.cancel.store(true, Ordering::Relaxed);
        self.send(VideoCommand::Pause);
    }

    pub fn stop(&mut self) {
        let generation = self.begin_generation();
        self.state = PlaybackState::Stopped;
        self.position = Duration::ZERO;
        self.cancel.store(true, Ordering::Relaxed);
        self.send(VideoCommand::Stop { generation });
    }

    pub fn seek(&mut self, position: Duration) {
        let generation = self.begin_generation();
        self.position = position;
        if self.state == PlaybackState::Finished {
            self.state = PlaybackState::Paused;
        }
        self.cancel.store(true, Ordering::Relaxed);
        self.send(VideoCommand::Seek {
            position,
            generation,
        });
    }

    /// Set the playback rate on the live player. No generation guard: the
    /// command applies to the worker's current player in channel order, and
    /// the widget resets its own rate to 1× on every load, which is the only
    /// path that replaces the worker player.
    pub fn set_speed(&mut self, rate: f32) {
        self.send(VideoCommand::SetSpeed { rate });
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
        let mut poll = WidgetVideoPoll {
            frame: None,
            events: self
                .pending_error
                .take()
                .map(VideoPlaybackEvent::Failed)
                .into_iter()
                .collect(),
        };

        if let Some(update) = self.frames.take()
            && update.generation == self.generation
            && update.sequence >= self.last_sequence
        {
            self.last_sequence = update.sequence;
            self.apply_snapshot(update.snapshot);
            if let Some(frame) = update.frame {
                self.frames.record_consumed(&frame);
                poll.frame = Some(frame);
            }
        }

        loop {
            match self.events.try_recv() {
                Ok(VideoWorkerEvent::Opened {
                    generation,
                    sequence,
                    snapshot,
                }) => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Opened);
                        if sequence > self.last_sequence {
                            self.last_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                Ok(VideoWorkerEvent::Seeked {
                    generation,
                    sequence,
                    snapshot,
                }) => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Seeked);
                        if sequence > self.last_sequence {
                            self.last_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                Ok(VideoWorkerEvent::Completed {
                    generation,
                    sequence,
                    snapshot,
                }) => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Completed);
                        if sequence > self.last_sequence {
                            self.last_sequence = sequence;
                            self.apply_snapshot(snapshot);
                        }
                    }
                }
                Ok(VideoWorkerEvent::Failed {
                    generation,
                    sequence,
                    error,
                }) => {
                    if generation == self.generation {
                        poll.events.push(VideoPlaybackEvent::Failed(error));
                        if sequence > self.last_sequence {
                            self.last_sequence = sequence;
                            self.state = PlaybackState::Stopped;
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if !self.worker_disconnected_reported {
                        self.worker_disconnected_reported = true;
                        self.state = PlaybackState::Stopped;
                        poll.events.push(VideoPlaybackEvent::Failed(
                            "video playback worker stopped unexpectedly".to_string(),
                        ));
                    }
                    break;
                }
            }
        }
        poll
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
        self.frames.invalidate(self.generation);
        self.generation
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

    fn send(&mut self, command: VideoCommand) {
        if self.commands.send(command).is_err() {
            self.state = PlaybackState::Stopped;
            self.worker_disconnected_reported = true;
            self.pending_error = Some("video playback worker stopped unexpectedly".to_string());
        }
    }
}

impl Drop for WidgetVideoPlayer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if self.commands.send(VideoCommand::Shutdown).is_err() {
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

fn run_video_worker(
    commands: std::sync::mpsc::Receiver<VideoCommand>,
    events: std::sync::mpsc::Sender<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    cancel: Arc<AtomicBool>,
) {
    #[cfg(not(feature = "video"))]
    let _ = &cancel;
    let mut player = VideoPlayer::new();
    let mut generation = 0_u64;
    let mut sequence = 0_u64;
    loop {
        let command = if player.is_playing() {
            match commands.recv_timeout(DECODE_POLL_INTERVAL) {
                Ok(command) => Some(command),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };

        match command {
            Some(VideoCommand::OpenLocal {
                path,
                generation: next_generation,
            }) => {
                generation = next_generation;
                player = VideoPlayer::new();
                #[cfg(feature = "video")]
                player.set_cancel_flag(Arc::clone(&cancel));
                cancel.store(false, Ordering::Relaxed);
                let result = player.open(&path);
                if !publish_open_result(
                    result,
                    &player,
                    &frames,
                    &events,
                    generation,
                    &mut sequence,
                ) {
                    break;
                }
            }
            Some(VideoCommand::OpenStream {
                video_url,
                audio_url,
                generation: next_generation,
            }) => {
                generation = next_generation;
                player = VideoPlayer::new();
                #[cfg(feature = "video")]
                player.set_cancel_flag(Arc::clone(&cancel));
                cancel.store(false, Ordering::Relaxed);
                let result = player.open_stream(&video_url, audio_url.as_deref());
                if !publish_open_result(
                    result,
                    &player,
                    &frames,
                    &events,
                    generation,
                    &mut sequence,
                ) {
                    break;
                }
            }
            Some(VideoCommand::Play) => {
                cancel.store(false, Ordering::Relaxed);
                player.play();
            }
            Some(VideoCommand::Pause) => {
                player.pause();
                cancel.store(false, Ordering::Relaxed);
            }
            Some(VideoCommand::Stop {
                generation: next_generation,
            }) => {
                generation = next_generation;
                player.stop();
                cancel.store(false, Ordering::Relaxed);
            }
            Some(VideoCommand::Seek {
                position,
                generation: next_generation,
            }) => {
                generation = next_generation;
                cancel.store(false, Ordering::Relaxed);
                match player.seek_and_decode(position) {
                    Ok(frame) => {
                        sequence = sequence.saturating_add(1);
                        let snapshot = VideoSnapshot::from_player(&player);
                        frames.publish(frame, snapshot, generation, sequence);
                        if events
                            .send(VideoWorkerEvent::Seeked {
                                generation,
                                sequence,
                                snapshot,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(error) => {
                        player.pause();
                        sequence = sequence.saturating_add(1);
                        if events
                            .send(VideoWorkerEvent::Failed {
                                generation,
                                sequence,
                                error: error.to_string(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
            Some(VideoCommand::SetSpeed { rate }) => player.set_speed(rate),
            Some(VideoCommand::Shutdown) => break,
            None => match player.advance_and_decode() {
                Ok(frame) => {
                    sequence = sequence.saturating_add(1);
                    let snapshot = VideoSnapshot::from_player(&player);
                    if snapshot.state == PlaybackState::Finished {
                        if events
                            .send(VideoWorkerEvent::Completed {
                                generation,
                                sequence,
                                snapshot,
                            })
                            .is_err()
                        {
                            break;
                        }
                    } else {
                        frames.publish(frame, snapshot, generation, sequence);
                    }
                }
                Err(error) => {
                    player.pause();
                    sequence = sequence.saturating_add(1);
                    if events
                        .send(VideoWorkerEvent::Failed {
                            generation,
                            sequence,
                            error: error.to_string(),
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            },
        }
    }
}

// ── FFmpeg-backed implementation ──────────────────────────────────────────

#[cfg(feature = "video")]
mod ffmpeg_impl {
    use super::{AUDIO_LEAD, DecodeOutcome, DecodedFrame, media_elapsed};

    #[allow(unsafe_code)]
    mod ffmpeg_interrupt;
    pub(super) use ffmpeg_interrupt::CancelableInput;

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
    use std::time::Duration;

    use ffmpeg::Rescale;
    use ffmpeg_next as ffmpeg;

    /// The audio output format every stream is resampled to: packed f32,
    /// stereo, 48 kHz — a fixed format keeps the rodio `SamplesBuffer`
    /// construction trivial.
    const AUDIO_RATE: u32 = 48_000;

    /// Samples buffered before one rodio append: 100ms of stereo f32. See
    /// `AudioPipeline::pending_samples` for why appends are chunked. The
    /// chunk size must exceed the tick gap (~33ms): the pending buffer only
    /// flushes during pump calls, so a queue chunk smaller than the gap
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
        video_pts_origin_ms: Option<u64>,
        pending_video_frame: Option<TimedVideoFrame>,
        audio: Option<AudioPipeline>,
    }

    struct TimedVideoFrame {
        pts_ms: u64,
        frame: DecodedFrame,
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
        /// Playback-ms covered by the samples queued so far; pumping stops
        /// once this passes the target.
        queued_until_ms: u64,
        /// After a seek, demuxers may resume at an earlier keyframe. Audio
        /// frames before this media timestamp are discarded instead of replayed.
        discard_before_ms: u64,
        /// Samples buffered toward the next player append. Appending one rodio
        /// source per resampled frame (~20ms) would queue dozens of
        /// tiny sources, and rodio's `clear()` blocks ~5ms per queued source
        /// — a seek would stall the playback worker. Buffering to
        /// `APPEND_CHUNK_SAMPLES` keeps the queue at a couple of sources.
        pending_samples: Vec<f32>,
        input_eof: bool,
        decoder_eof: bool,
        /// Playback rate, mirroring the rodio Player's speed so `consumed()`
        /// can convert its wall-equivalent `get_pos()` back to media time.
        speed: f32,
        /// Rolling audio clock: completed media time plus the small set of
        /// chunk durations still queued on the player.
        audio_clock: AudioClock,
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
            let audio = match AudioPipeline::open(audio_source, cancel) {
                Ok(audio) => Some(audio),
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
                    None
                }
            };

            Ok(Self {
                input,
                video_stream_index,
                decoder,
                scaler,
                time_base,
                duration_ms,
                video_input_eof: false,
                video_decoder_eof: false,
                video_pts_origin_ms: None,
                pending_video_frame: None,
                audio,
            })
        }

        #[cfg(test)]
        #[must_use]
        pub(super) fn has_audio(&self) -> bool {
            self.audio.is_some()
        }

        /// Consumed audio time — the master clock while audio is live.
        #[must_use]
        pub fn audio_consumed(&self) -> Option<Duration> {
            self.audio.as_ref().map(AudioPipeline::consumed)
        }

        /// Whether the audio stream has truly ended: decoder EOF reached and
        /// every queued sample consumed. Distinct from temporary starvation
        /// (decoder not at EOF), which must keep freezing the master clock.
        #[must_use]
        pub fn audio_finished(&self) -> bool {
            self.audio.as_ref().is_some_and(AudioPipeline::is_finished)
        }

        #[cfg(test)]
        #[must_use]
        pub fn audio_queue_len(&self) -> Option<usize> {
            self.audio.as_ref().map(|audio| audio.player.len())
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
        /// across seeks otherwise), and drop any queued audio. `resume_audio`
        /// re-starts the audio output when the player was Playing — rodio's
        /// `clear()` leaves its player paused, so skipping the resume would
        /// silence audio after every seek.
        pub fn reset_after_seek(&mut self, target: Duration, resume_audio: bool) {
            let timestamp_us = target.as_micros() as i64;
            if let Err(error) = self.input.seek(timestamp_us, ..) {
                log::warn!("video seek to {target:?} failed: {error}");
            }
            self.decoder.flush();
            self.video_input_eof = false;
            self.video_decoder_eof = false;
            self.pending_video_frame = None;
            if let Some(audio) = &mut self.audio {
                audio.reset_after_seek(target);
                if resume_audio {
                    audio.player.play();
                }
            }
        }

        pub fn pause_audio(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.player.pause();
            }
        }

        /// Forward the playback rate to the audio output. The master clock
        /// then advances at rate on its own (consumed audio is reported in
        /// wall time under rodio's Speed wrapper and scaled back per read).
        pub fn set_speed(&mut self, rate: f32) {
            if let Some(audio) = &mut self.audio {
                audio.set_speed(rate);
            }
        }

        pub fn resume_audio(&mut self) {
            if let Some(audio) = &mut self.audio {
                audio.player.play();
            }
        }

        /// Queue audio up to `target` on the playback clock.
        pub fn pump_audio_until(&mut self, target: Duration) -> anyhow::Result<()> {
            if let Some(audio) = &mut self.audio {
                audio.pump_until(target)?;
            }
            Ok(())
        }

        #[must_use]
        pub fn video_finished(&self) -> bool {
            self.video_decoder_eof
        }

        #[must_use]
        pub fn presentation_finished(&self) -> bool {
            self.video_decoder_eof && self.audio.as_ref().is_none_or(AudioPipeline::is_finished)
        }

        /// Decode the video frame closest to `target` time.
        ///
        /// Decoder output is always drained before another packet is sent.
        /// Packet EOF is flushed through the decoder so delayed frames remain
        /// visible; temporary `EAGAIN` is a pending observation, not failure.
        pub fn decode_frame_at(&mut self, target: Duration) -> anyhow::Result<DecodeOutcome> {
            let target_ms = target.as_millis() as u64;
            let mut best_frame: Option<DecodedFrame> = None;

            if let Some(pending) = self.pending_video_frame.take() {
                if pending.pts_ms > target_ms {
                    self.pending_video_frame = Some(pending);
                    return Ok(DecodeOutcome::Pending);
                }
                best_frame = Some(pending.frame);
            }

            loop {
                let mut decoded = ffmpeg::util::frame::video::Video::empty();
                loop {
                    match self.decoder.receive_frame(&mut decoded) {
                        Ok(()) => {
                            let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
                            if pts < 0 {
                                continue;
                            }
                            let source_frame_ms =
                                pts.rescale(self.time_base, (1, 1000)).max(0) as u64;
                            let origin_ms =
                                *self.video_pts_origin_ms.get_or_insert(source_frame_ms);
                            let frame_ms = source_frame_ms.saturating_sub(origin_ms);
                            let frame =
                                self.scale_frame(&decoded, Duration::from_millis(frame_ms))?;
                            if frame_ms > target_ms {
                                self.pending_video_frame = Some(TimedVideoFrame {
                                    pts_ms: frame_ms,
                                    frame,
                                });
                                return Ok(match best_frame {
                                    Some(frame) => DecodeOutcome::Frame(frame),
                                    None => DecodeOutcome::Pending,
                                });
                            }
                            best_frame = Some(frame);
                        }
                        Err(ffmpeg::Error::Eof) => {
                            self.video_decoder_eof = true;
                            return Ok(match best_frame {
                                Some(frame) => DecodeOutcome::Frame(frame),
                                None => DecodeOutcome::EndOfStream,
                            });
                        }
                        Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                            break;
                        }
                        Err(error) => {
                            return Err(anyhow::anyhow!("video receive error: {error}"));
                        }
                    }
                }

                if self.video_decoder_eof {
                    return Ok(match best_frame {
                        Some(frame) => DecodeOutcome::Frame(frame),
                        None => DecodeOutcome::EndOfStream,
                    });
                }
                if self.video_input_eof {
                    return Ok(match best_frame {
                        Some(frame) => DecodeOutcome::Frame(frame),
                        None => DecodeOutcome::Pending,
                    });
                }

                let mut packet = ffmpeg::Packet::empty();
                match packet.read(&mut self.input) {
                    Ok(()) if packet.stream() != self.video_stream_index => continue,
                    Ok(()) => {
                        self.decoder
                            .send_packet(&packet)
                            .map_err(|error| anyhow::anyhow!("video send error: {error}"))?;
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.video_input_eof = true;
                        self.decoder
                            .send_eof()
                            .map_err(|error| anyhow::anyhow!("video EOF flush error: {error}"))?;
                    }
                    Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                        return Ok(match best_frame {
                            Some(frame) => DecodeOutcome::Frame(frame),
                            None => DecodeOutcome::Pending,
                        });
                    }
                    Err(error) => {
                        return Err(anyhow::anyhow!("video packet read error: {error}"));
                    }
                }
            }
        }

        fn scale_frame(
            &mut self,
            decoded: &ffmpeg::util::frame::video::Video,
            presentation_time: Duration,
        ) -> anyhow::Result<DecodedFrame> {
            let mut bgra_frame = ffmpeg::util::frame::video::Video::empty();
            self.scaler
                .run(decoded, &mut bgra_frame)
                .map_err(|error| anyhow::anyhow!("scale error: {error}"))?;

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
        ) -> anyhow::Result<Self> {
            let input = open_input(source, cancel)
                .map_err(|error| anyhow::anyhow!("failed to open audio source: {error}"))?;

            let stream = input
                .streams()
                .best(ffmpeg::media::Type::Audio)
                .ok_or_else(|| anyhow::anyhow!("no audio stream found"))?;
            let stream_index = stream.index();
            let time_base = stream.time_base();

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

            Ok(Self {
                input,
                stream_index,
                time_base,
                decoder,
                resampler,
                _device_sink: device_sink,
                player,
                queued_until_ms: 0,
                discard_before_ms: 0,
                pending_samples: Vec::new(),
                input_eof: false,
                decoder_eof: false,
                speed: 1.0,
                audio_clock: AudioClock::default(),
            })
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

        /// Consumed audio time: completed chunks plus the position within the
        /// currently-playing chunk. This is the master playback clock while
        /// audio is live.
        fn consumed(&self) -> Duration {
            let queued_sources = self.player.len();
            // get_pos() is wall-equivalent under rodio's Speed wrapper
            // (media / rate): scale back to media time so the master clock
            // stays a media clock at any rate.
            let position = if queued_sources > 0 {
                media_elapsed(self.player.get_pos(), self.speed)
            } else {
                Duration::ZERO
            };
            self.audio_clock.consumed(queued_sources, position)
        }

        /// Set the playback rate on the output player and mirror it for
        /// `consumed()`. Speed survives seeks on the player (`clear()` keeps
        /// its rate); only a fresh open resets it to 1.0.
        fn set_speed(&mut self, rate: f32) {
            self.speed = rate;
            self.player.set_speed(rate);
        }

        /// Total appended audio time — every chunk that reached the
        /// output player, consumed or not.
        #[cfg(test)]
        fn appended_total(&self) -> Duration {
            self.audio_clock.appended_total()
        }

        fn reset_after_seek(&mut self, target: Duration) {
            let timestamp_us = target.as_micros() as i64;
            if let Err(error) = self.input.seek(timestamp_us, ..) {
                log::warn!("audio seek to {target:?} failed: {error}");
            }
            self.decoder.flush();
            self.player.clear();
            self.queued_until_ms = target.as_millis() as u64;
            self.discard_before_ms = target.as_millis() as u64;
            self.pending_samples.clear();
            self.input_eof = false;
            self.decoder_eof = false;
            self.audio_clock.clear();
            // Rebuild the resampler from the decoder's (unchanged)
            // parameters — swr has no reset, and stale buffered samples
            // from before the seek would play as a glitch.
            if let Ok(resampler) = Self::build_resampler(&self.decoder) {
                self.resampler = resampler;
            }
        }

        /// Required decode high-water mark from one snapshot: the requested
        /// playback target, or actual consumed media position plus the lead
        /// when a fast output device has drained the queue. This remains
        /// independent of the rebased reported position, so a clock rebase
        /// cannot starve audio.
        pub(super) fn pump_target_ms(
            requested: Duration,
            queued_until_ms: u64,
            queued: Duration,
        ) -> u64 {
            let consumed_absolute_ms = queued_until_ms.saturating_sub(queued.as_millis() as u64);
            (requested.as_millis() as u64)
                .max(consumed_absolute_ms.saturating_add(AUDIO_LEAD.as_millis() as u64))
        }

        /// Demux, decode, resample, and queue audio until the queued samples
        /// cover `target` on the playback clock. EOF flushes both the decoder
        /// and the final partial sample chunk.
        fn pump_until(&mut self, target: Duration) -> anyhow::Result<()> {
            // Snapshot the high-water mark once. Recomputing it from the
            // live consumed counter would let a fast-draining sink move the
            // target forward on every iteration and decode to EOF in one
            // call; the next worker tick takes a fresh snapshot.
            let consumed = self.consumed();
            let queued = self.audio_clock.appended_total().saturating_sub(consumed);
            let target_ms = Self::pump_target_ms(target, self.queued_until_ms, queued);
            if self.decoder_eof || self.queued_until_ms >= target_ms {
                return Ok(());
            }

            loop {
                let mut decoded = ffmpeg::frame::Audio::empty();
                loop {
                    match self.decoder.receive_frame(&mut decoded) {
                        Ok(()) => self.queue_decoded_frame(&decoded)?,
                        Err(ffmpeg::Error::Eof) => {
                            self.decoder_eof = true;
                            flush_pending_samples(
                                &mut self.pending_samples,
                                &mut self.audio_clock,
                                &self.player,
                            );
                            return Ok(());
                        }
                        Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                            break;
                        }
                        Err(error) => {
                            return Err(anyhow::anyhow!("audio receive error: {error}"));
                        }
                    }
                }

                if self.queued_until_ms >= target_ms {
                    return Ok(());
                }
                if self.input_eof {
                    return Ok(());
                }

                let mut packet = ffmpeg::Packet::empty();
                match packet.read(&mut self.input) {
                    Ok(()) if packet.stream() != self.stream_index => continue,
                    Ok(()) => self
                        .decoder
                        .send_packet(&packet)
                        .map_err(|error| anyhow::anyhow!("audio send error: {error}"))?,
                    Err(ffmpeg::Error::Eof) => {
                        self.input_eof = true;
                        self.decoder
                            .send_eof()
                            .map_err(|error| anyhow::anyhow!("audio EOF flush error: {error}"))?;
                    }
                    Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::error::EAGAIN => {
                        return Ok(());
                    }
                    Err(error) => {
                        return Err(anyhow::anyhow!("audio packet read error: {error}"));
                    }
                }
            }
        }

        fn queue_decoded_frame(&mut self, decoded: &ffmpeg::frame::Audio) -> anyhow::Result<()> {
            let pts = decoded.timestamp().or_else(|| decoded.pts()).unwrap_or(0);
            if pts >= 0 {
                let frame_ms = pts.rescale(self.time_base, (1, 1000)).max(0) as u64;
                self.queued_until_ms = self.queued_until_ms.max(frame_ms);
                if frame_ms < self.discard_before_ms {
                    return Ok(());
                }
                self.discard_before_ms = 0;
            }

            let mut resampled = ffmpeg::frame::Audio::empty();
            let mut delay = self
                .resampler
                .run(decoded, &mut resampled)
                .map_err(|error| anyhow::anyhow!("audio resample error: {error}"))?;
            append_frame(
                &mut self.pending_samples,
                &mut self.audio_clock,
                &self.player,
                &resampled,
            );

            let mut guard = 0;
            while delay.is_some() && guard < 64 {
                let mut drained = ffmpeg::frame::Audio::empty();
                delay = self
                    .resampler
                    .flush(&mut drained)
                    .map_err(|error| anyhow::anyhow!("audio resample flush error: {error}"))?;
                append_frame(
                    &mut self.pending_samples,
                    &mut self.audio_clock,
                    &self.player,
                    &drained,
                );
                guard += 1;
            }
            Ok(())
        }

        fn is_finished(&self) -> bool {
            self.decoder_eof && self.pending_samples.is_empty() && self.player.empty()
        }
    }

    /// Buffer one resampled audio frame toward the next player append,
    /// flushing the buffer as a single rodio source once it holds
    /// `APPEND_CHUNK_SAMPLES`. A free function taking the disjoint fields
    /// so the demux loop can hold `&mut input` while appending — an `&mut
    /// self` method would conflict with the iterator's borrow.
    fn append_frame(
        pending_samples: &mut Vec<f32>,
        audio_clock: &mut AudioClock,
        player: &rodio::Player,
        frame: &ffmpeg::frame::Audio,
    ) {
        if frame.samples() == 0 {
            return;
        }
        // Packed f32: one plane of interleaved stereo samples.
        let bytes = frame.data(0);
        for chunk in bytes.chunks_exact(4) {
            pending_samples.push(f32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        if pending_samples.len() >= APPEND_CHUNK_SAMPLES || player.len() == 0 {
            // Also flush when no source is queued: `Player::empty()` remains
            // true until playback starts and would split a fast decode burst
            // into dozens of tiny sources.
            flush_pending_samples(pending_samples, audio_clock, player);
        }
    }

    fn flush_pending_samples(
        pending_samples: &mut Vec<f32>,
        audio_clock: &mut AudioClock,
        player: &rodio::Player,
    ) {
        if pending_samples.is_empty() {
            return;
        }
        let samples = std::mem::take(pending_samples);
        let duration = Duration::from_secs_f64(samples.len() as f64 / 2.0 / AUDIO_RATE as f64);
        audio_clock.push(duration);
        player.append(rodio::buffer::SamplesBuffer::new(
            std::num::NonZero::new(2).expect("nonzero channel count"),
            std::num::NonZero::new(AUDIO_RATE).expect("nonzero sample rate"),
            samples,
        ));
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
mod tests {
    use super::*;
    use std::time::Duration;

    fn opus_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-opus.mp4")
    }

    fn playback_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-lifecycle.mp4")
    }

    fn nonzero_pts_fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-nonzero-pts.mp4")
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

        let mut player = VideoPlayer::new();
        player.open(&path).expect("open");
        player.play();
        // Position the master clock at the reference extraction point — the
        // clock is wall-time-derived, so `seek` (not accumulated deltas) is
        // how tests and callers land on a specific timestamp.
        player.seek(Duration::from_millis(500));
        let frame = player
            .advance_and_decode()
            .expect("advance")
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
    #[test]
    fn opening_video_returns_first_frame_while_paused() {
        let path = playback_fixture();
        let mut player = VideoPlayer::new();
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
    #[test]
    fn future_frame_waits_for_its_presentation_timestamp() {
        let path = playback_fixture();
        let mut player = VideoPlayer::new();
        player.open(&path).expect("open returns the poster frame");
        player.play();

        let frame = player
            .advance_and_decode()
            .expect("early playback tick is not a decode failure");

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
    #[test]
    fn nonzero_source_pts_is_normalized_to_the_playback_timeline() {
        let mut player = VideoPlayer::new();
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
    /// post: pending-frame high-water is one and one poll drains the latest frame.
    /// [P1] Constraining: coalescing may replace stale frames but never duplicate them.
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
        assert!(player.poll().frame.is_some(), "latest frame is delivered");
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
            "completed audio-bound playback reports its media duration exactly"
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
        let mut player = WidgetVideoPlayer {
            commands,
            events,
            frames,
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::from_secs(1),
            pending_error: None,
            generation: 1,
            last_sequence: 2,
            worker_disconnected_reported: false,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };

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
        let mut player = WidgetVideoPlayer {
            commands,
            events,
            frames: LatestFrameMailbox::default(),
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            pending_error: None,
            generation: 7,
            last_sequence: 0,
            worker_disconnected_reported: false,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };

        assert_eq!(
            player.poll().events,
            vec![
                VideoPlaybackEvent::Failed("first".to_string()),
                VideoPlaybackEvent::Failed("second".to_string()),
            ]
        );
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
        let mut player = WidgetVideoPlayer {
            commands,
            events,
            frames: LatestFrameMailbox::default(),
            state: PlaybackState::Playing,
            position: Duration::ZERO,
            duration: Duration::ZERO,
            pending_error: None,
            generation: 0,
            last_sequence: 0,
            worker_disconnected_reported: false,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };

        assert_eq!(
            player.poll().error(),
            Some("video playback worker stopped unexpectedly")
        );
        assert!(
            player.poll().error().is_none(),
            "fatal event is delivered once"
        );
        assert!(!player.is_playing(), "disconnection is terminal");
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
    #[test]
    fn opening_video_with_audio_stream_sets_up_audio_pipeline() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let path = opus_fixture();
        let mut player = VideoPlayer::new();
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
        let mut player = VideoPlayer::new();
        player.position_at_play = Duration::from_secs(12);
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

    /// FFmpeg `set_clock_at` and Chromium `SetPlaybackRate` preserve the
    /// current media value while resetting the wall reference. Check the same
    /// rate-scaled equation and anchor commit without an audio device.
    #[test]
    fn clock_rebase_commits_rate_scaled_wall_time() {
        let start = std::time::Instant::now();
        let mut player = VideoPlayer::new();
        player.state = PlaybackState::Playing;
        player.position_at_play = Duration::from_millis(500);
        player.playing_since = Some(start);
        player.speed = 1.5;

        let first = start + Duration::from_millis(200);
        assert_eq!(player.wall_position_at(first), Duration::from_millis(800));
        player.rebase_clock_at(first);
        assert_eq!(player.position_at_play, Duration::from_millis(800));
        assert_eq!(player.playing_since, Some(first));

        let second = first + Duration::from_millis(100);
        assert_eq!(player.wall_position_at(second), Duration::from_millis(950));
        player.rebase_clock_at(second);
        assert_eq!(player.position_at_play, Duration::from_millis(950));
        assert_eq!(player.playing_since, Some(second));
    }

    /// Audio-bound ticks retain the wall candidate's lead as `wall_debt`;
    /// a later wall-bound tick clears it instead of losing the elapsed time.
    #[cfg(feature = "video")]
    #[test]
    fn clock_rebase_preserves_and_clears_wall_debt() {
        let start = std::time::Instant::now();
        let mut player = VideoPlayer::new();
        player.state = PlaybackState::Playing;
        player.playing_since = Some(start);

        let first = start + Duration::from_millis(400);
        player.rebase_clock_reading_at(
            first,
            Some((Duration::from_millis(100), Duration::from_millis(100))),
        );
        assert_eq!(player.position_at_play, Duration::from_millis(100));
        assert_eq!(player.wall_debt, Duration::from_millis(300));

        let second = first + Duration::from_millis(400);
        player.rebase_clock_reading_at(
            second,
            Some((Duration::from_millis(200), Duration::from_millis(200))),
        );
        assert_eq!(player.position_at_play, Duration::from_millis(200));
        assert_eq!(player.wall_debt, Duration::from_millis(600));

        let third = second + Duration::from_millis(100);
        player.rebase_clock_reading_at(
            third,
            Some((Duration::from_millis(1000), Duration::from_millis(1000))),
        );
        assert_eq!(player.position_at_play, Duration::from_millis(900));
        assert_eq!(player.wall_debt, Duration::ZERO);
        assert_eq!(
            player.audio_consumed_at_play,
            Some(Duration::from_millis(1000))
        );
    }

    /// THE STARVATION TEST — the discriminating property of the
    /// lower-of(audio, wall) clock: when the audio queue drains (tick
    /// callbacks starved by a busy editor), the wall candidate keeps moving
    /// but the audio candidate freezes, so the reported position must FREEZE
    /// with the audio instead of advancing on wall time.
    #[cfg(feature = "video")]
    #[test]
    fn playback_clock_freezes_when_audio_queue_starves() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let path = opus_fixture();
        let mut player = VideoPlayer::new();
        player.open(&path).expect("open");
        player.play();
        // Pump normally for a moment — audio flowing, clock advancing.
        for _ in 0..10 {
            player.advance_and_decode().expect("advance");
        }
        // The audio candidate advances only when the output device consumes
        // real samples; immediate decode calls alone do not advance time. Wait
        // for the first consumed sample (bounded): under local parallel test
        // execution the default sink can lag its first consumption past a fixed
        // sleep — the 2026-10-26 flake — while CI runs serially with a consuming
        // null sink. Pump while waiting so the queue keeps feeding.
        let consume_deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if player.position() > Duration::ZERO {
                break;
            }
            assert!(
                std::time::Instant::now() < consume_deadline,
                "audio clock never advanced before starvation — the device \
                 consumed no samples in 2s"
            );
            player.advance_and_decode().expect("advance");
            std::thread::sleep(Duration::from_millis(20));
        }

        // Sample the queue first, then take the position baseline. No pump
        // runs between these reads, so the baseline is at or after the
        // consumed sample and the queue bound stays conservative: playback
        // can advance by no more than the measured lead plus slack.
        let appended_before_starvation = player.audio_appended();
        let consumed_before_starvation = player
            .decoder
            .as_ref()
            .and_then(VideoDecoderInner::audio_consumed)
            .unwrap_or(Duration::ZERO);
        let queued_before_starvation =
            appended_before_starvation.saturating_sub(consumed_before_starvation);
        let position_before_starvation = player.position();

        // Starve: no pumping for one wall window (a busy editor's late
        // callbacks). A fast sink may have consumed ahead of wall, so the
        // lower candidate can advance while wall catches up — but only by
        // the audio lead the pump maintains, not by the full wall window.
        let starvation_window = Duration::from_millis(500);
        let max_audio_lead = AUDIO_LEAD + Duration::from_millis(100);
        assert!(
            queued_before_starvation < starvation_window,
            "starvation window must exceed the queued lead to distinguish the clocks: {queued_before_starvation:?}"
        );
        assert!(
            max_audio_lead < starvation_window,
            "the catch-up bound must be inside the starvation window"
        );
        std::thread::sleep(starvation_window);
        let position_after_lead = player.position();
        let window_one_advance = position_after_lead.saturating_sub(position_before_starvation);
        assert!(
            window_one_advance <= max_audio_lead,
            "clock advanced {window_one_advance:?} beyond the audio lead {max_audio_lead:?} \
             with queued={queued_before_starvation:?}"
        );
        assert!(
            window_one_advance < starvation_window,
            "clock must be audio-bound, not wall-bound: advanced {window_one_advance:?} \
             in {starvation_window:?} with queued={queued_before_starvation:?} \
             before={position_before_starvation:?} after={position_after_lead:?} debt={:?} since={:?}",
            player.wall_debt,
            player.playing_since.map(|since| since.elapsed()),
        );

        // Window 2: the queue is now drained — consumed audio is frozen, so
        // the clock must freeze with it. (The wall-clock design fails this
        // window by advancing another 400ms.)
        std::thread::sleep(Duration::from_millis(400));
        let position_after_starvation = player.position();
        let window_two_advance = position_after_starvation.saturating_sub(position_after_lead);
        assert!(
            window_two_advance < Duration::from_millis(50),
            "clock must freeze once the audio queue is drained: advanced \
             {window_two_advance:?} with no audio flowing"
        );
    }

    /// Audio must actually flow: after a short playing window, samples are
    /// queued on the output player — not just a pipeline that exists.
    #[test]
    fn audio_pumps_ahead_of_the_playback_clock() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let path = opus_fixture();
        let mut player = VideoPlayer::new();
        player.open(&path).expect("open");
        player.play();
        // The clock is wall-time-derived: seek to 1s, then tick as the
        // widget loop does. Position must hold >= 1s and advance with wall
        // time, and audio must actually be queued on the output player.
        player.seek(Duration::from_secs(1));
        // Seek rebases exactly: position is at the seek target (plus only
        // sub-100ms wall time), never target + pre-seek elapsed.
        assert!(player.position() < Duration::from_millis(1_100));
        for _ in 0..30 {
            player.advance_and_decode().expect("advance");
        }
        let position_after_ticks = player.position();
        assert!(position_after_ticks >= Duration::from_secs(1));
        assert!(
            player.has_audio(),
            "audio pipeline must survive playback ticks"
        );
        assert!(
            player.audio_appended() > Duration::ZERO,
            "audio samples must reach the output player after seeking into the stream"
        );
        let consumption_deadline = std::time::Instant::now() + Duration::from_millis(500);
        while player.position() <= position_after_ticks
            && std::time::Instant::now() < consumption_deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            player.position() > position_after_ticks,
            "the audio-bound candidate must advance when the default device consumes samples"
        );
        // Pause freezes the clock. Capture AFTER pause() — rodio's position
        // control updates on a 5ms periodic tick, so one final update can
        // land just after the pause; bounded jitter, not clock drift.
        player.pause();
        let paused_at = player.position();
        std::thread::sleep(Duration::from_millis(50));
        let drift_after_pause = player.position().saturating_sub(paused_at);
        assert!(
            drift_after_pause < Duration::from_millis(10),
            "clock must freeze on pause (drifted {drift_after_pause:?} — rodio updates every 5ms)"
        );
        assert_ne!(player.state(), PlaybackState::Playing);
    }

    /// `set_speed` rebases the audio-bound candidate: the elapsed audio
    /// already folded into `position_at_play` must not be added a second time.
    #[test]
    fn set_speed_keeps_audio_candidate_continuous() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let path = opus_fixture();
        let mut player = VideoPlayer::new();
        player.open(&path).expect("open");
        player.play();

        // Wait until the audio candidate has real elapsed audio to fold.
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while player.position() < Duration::from_millis(300) {
            assert!(
                std::time::Instant::now() < deadline,
                "audio candidate never reached 300ms — the device consumed no samples"
            );
            player.advance_and_decode().expect("advance");
            std::thread::sleep(Duration::from_millis(10));
        }

        let wall_start = std::time::Instant::now();
        let before = player.position();
        player.set_speed(1.5);
        let after = player.position();
        let wall_elapsed = wall_start.elapsed();
        let jump = after.saturating_sub(before);
        // The only legitimate advance between the two reads is real elapsed
        // wall time at the new rate (plus scheduler slack). The bug added the
        // whole elapsed-audio history a second time on top of that.
        let allowed = media_elapsed(wall_elapsed, 1.5) + Duration::from_millis(100);
        assert!(
            jump <= allowed,
            "set_speed must not re-add elapsed audio: {before:?} -> {after:?} \
             (jump {jump:?}, allowed {allowed:?} over {wall_elapsed:?} wall)"
        );

        // The rebased clock must keep advancing, not freeze.
        let resume_deadline = std::time::Instant::now() + Duration::from_secs(2);
        while player.position() <= after {
            assert!(
                std::time::Instant::now() < resume_deadline,
                "clock froze after set_speed"
            );
            player.advance_and_decode().expect("advance");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// When the audio stream ends before the video, the audio candidate must
    /// hand the remaining tail to a rebased wall candidate: position keeps
    /// advancing, tail frames decode, and playback reaches Finished.
    #[test]
    fn audio_ending_before_video_falls_back_to_wall_clock_for_tail() {
        let _device_lock = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("short-audio-long-video.mp4");
        // Blocking spawn is acceptable in a test (bounded, no GPUI executor
        // on this thread) — same justification as the BGRA ground-truth test.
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
            "ffmpeg fixture generation failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        let mut player = VideoPlayer::new();
        player.open(&path).expect("open");
        assert!(player.has_audio(), "fixture must carry an audio stream");
        let duration = player.duration();
        assert!(
            duration >= Duration::from_millis(1_500),
            "the video tail must outlast the 400ms audio: {duration:?}"
        );
        player.play();

        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        let mut max_position = Duration::ZERO;
        let mut saw_tail_frame = false;
        while player.state() != PlaybackState::Finished && std::time::Instant::now() < deadline {
            if let Some(frame) = player.advance_and_decode().expect("advance") {
                if frame.presentation_time > Duration::from_millis(600) {
                    saw_tail_frame = true;
                }
            }
            max_position = max_position.max(player.position());
            std::thread::sleep(Duration::from_millis(5));
        }

        assert_eq!(
            player.state(),
            PlaybackState::Finished,
            "playback must reach Finished; position={:?} max={max_position:?}",
            player.position()
        );
        assert!(
            max_position > Duration::from_millis(800),
            "the clock must advance past the 400ms audio into the video tail \
             (max position {max_position:?})"
        );
        assert!(
            saw_tail_frame,
            "frames past the audio end must decode once the wall-clock tail takes over"
        );
        assert_eq!(
            player.position(),
            duration,
            "finished playback reports the full media duration"
        );
    }

    /// expect: Packet exhaustion finishes playback even when duration metadata
    /// is unavailable, and later ticks remain quiet.
    /// [P1] Motivating: completed media never becomes an unbounded error loop.
    /// pre: a playable source is positioned near its final packets.
    /// post: state becomes Finished without an error from repeated advances.
    /// [P9] Constraining: terminal feedback must reduce, not reinforce, polling.
    #[test]
    fn packet_exhaustion_finishes_unknown_duration_playback_once() {
        let path = playback_fixture();
        let mut player = VideoPlayer::new();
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
                .is_some(),
            "seeking after EOF makes frames decodable again"
        );
    }

    /// End-to-end streaming against the live source the requirement names:
    /// resolve the platform URL to its DASH pair, open both inputs, decode
    /// video, and queue audio. `#[ignore]`d because it needs network and
    /// live YouTube URLs (which expire); run explicitly with
    /// `cargo test -p hkask-media-widget -- --ignored`.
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

        let mut player = VideoPlayer::new();
        player
            .open_stream(&stream_urls.video, stream_urls.audio.as_deref())
            .expect("open both inputs");
        assert!(player.has_audio(), "audio pipeline must be live");
        player.play();
        let frame = player
            .advance_and_decode()
            .expect("advance")
            .expect("first frame decodes from the stream");
        assert!(frame.width > 0 && frame.height > 0);
        // The audio candidate advances with REAL consumed audio — instant
        // ticks no longer fake time (the wall-delta clock did).
        // Give rodio real time to consume, then pump and assert.
        std::thread::sleep(Duration::from_millis(300));
        for _ in 0..3 {
            player.advance_and_decode().expect("advance");
        }
        // position is bounded by the consumed-audio candidate while audio is
        // live — advancing position IS the proof that streamed audio flowed
        // to the output. (Queue length is the wrong oracle: a healthy player
        // consumes the queue, so it is routinely empty during playback.)
        assert!(
            player.position() > Duration::from_millis(50),
            "the audio-bound candidate must advance with consumed streamed audio"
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
