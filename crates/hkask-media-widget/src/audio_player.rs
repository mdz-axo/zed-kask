//! Audio playback via `rodio` (already in the zed-kask workspace).
//!
//! Uses the rodio 0.22+ API: `DeviceSinkBuilder` → `MixerDeviceSink`,
//! `MixerDeviceSink::mixer()`, `Player::connect_new`, `Decoder`.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rodio::{Decoder, DeviceSinkBuilder, Source};
use symphonia_adapter_libopus::OpusDecoder;
use symphonia_core::audio::{AudioBufferRef, Channels};
use symphonia_core::codecs::{
    CODEC_TYPE_OPUS, CodecDescriptor, CodecParameters, Decoder as SymphoniaDecoder, DecoderOptions,
    FinalizeResult,
};
use symphonia_core::errors::Result as SymphoniaResult;
use symphonia_core::formats::Packet;
use symphonia_core::support_codec;

use crate::transport::{media_elapsed, wall_deadline};
#[cfg(test)]
use crate::video_decoder::PlaybackBudgetConfig;
use crate::video_decoder::{
    DISPLAY_POLL_INTERVAL, PlaybackBudget, PlaybackBudgetError, PlaybackPermit, PlaybackWork,
};

/// Encoded source bytes shared with the decoder so `stop()` can re-park a
/// fresh decoder at position zero without re-reading (or unloading) the
/// media. `Arc` keeps the re-arm a refcount bump, not a second copy.
type SharedAudioBytes = Arc<[u8]>;
type AudioDecoder = Decoder<Cursor<SharedAudioBytes>>;

const AUDIO_COMMAND_QUEUE_LIMIT: usize = 16;

/// Audio playback state and controls, backed by `rodio`.
pub struct AudioPlayer {
    inner: Mutex<AudioInner>,
    budget: Arc<PlaybackBudget>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AudioSnapshot {
    pub is_playing: bool,
    pub position: Duration,
    pub duration: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AudioPoll {
    Snapshot(AudioSnapshot),
    RetryAfter(Duration),
}

enum SeekTarget {
    Absolute(Duration),
    Fraction(f32),
}

enum AudioCommand {
    Load(SharedAudioBytes),
    SetSpeed(f32),
    SetPlaying(bool),
    Stop,
    Seek(SeekTarget),
}

impl AudioCommand {
    fn work(&self, inner: &AudioInner) -> PlaybackWork {
        match self {
            Self::Load(_) => PlaybackWork::Open,
            Self::Seek(_) => PlaybackWork::Seek,
            Self::SetPlaying(true) if inner.player.is_none() && inner.pending_source.is_some() => {
                if inner.pending_seek.is_some() {
                    PlaybackWork::Seek
                } else {
                    PlaybackWork::Open
                }
            }
            Self::Stop if inner.pending_source.is_none() && inner.source_bytes.is_some() => {
                PlaybackWork::Open
            }
            Self::SetSpeed(_) | Self::SetPlaying(_) | Self::Stop => PlaybackWork::Command,
        }
    }
}

struct AudioInner {
    device_sink: Option<rodio::MixerDeviceSink>,
    /// The decoded source awaiting its first play/seek — loading decodes
    /// and parses duration but defers the output device + player
    /// construction, so a machine with no audio hardware (headless
    /// sessions, CI runners) can still load and read positions (the
    /// eager device open failed the whole load on CI, 2026-11-07).
    pending_source: Option<AudioDecoder>,
    /// The encoded bytes behind `pending_source`/`player`, retained so
    /// `stop()` can rewind by re-parking a fresh decoder instead of
    /// unloading the source (after which `toggle()` had nothing to play).
    source_bytes: Option<SharedAudioBytes>,
    /// A seek requested while no player exists — parked and reported by
    /// `position()` so the transport stays honest without a device, and
    /// applied when the deferred player is constructed.
    pending_seek: Option<Duration>,
    player: Option<rodio::Player>,
    duration: Duration,
    /// Playback rate. rodio's `Speed` wrapper reports positions in wall time
    /// (media / rate) and expects wall-equivalent seek targets, so every
    /// media-time read multiplies by it and the seek target divides by it.
    speed: f32,
    commands: VecDeque<AudioCommand>,
    desired_playing: bool,
    budget_frozen: bool,
    last_poll_charge: Option<Instant>,
}

/// Supplies the mono/stereo channel metadata that Symphonia's MP4 demuxer
/// leaves inside OpusHead; the upstream libopus adapter requires it separately.
struct Mp4OpusDecoder {
    inner: OpusDecoder,
    params: CodecParameters,
}

impl SymphoniaDecoder for Mp4OpusDecoder {
    fn try_new(params: &CodecParameters, options: &DecoderOptions) -> SymphoniaResult<Self> {
        let mut params = params.clone();
        if params.channels.is_none()
            && params.channel_layout.is_none()
            && let Some(extra_data) = params.extra_data.as_ref()
            && extra_data.starts_with(b"OpusHead")
        {
            let channels = match extra_data.get(9) {
                Some(1) => Some(Channels::FRONT_LEFT),
                Some(2) => Some(Channels::FRONT_LEFT | Channels::FRONT_RIGHT),
                _ => None,
            };
            if let Some(channels) = channels {
                params.with_channels(channels);
            }
        }
        let inner = OpusDecoder::try_new(&params, options)?;
        Ok(Self { inner, params })
    }

    fn supported_codecs() -> &'static [CodecDescriptor] {
        &[support_codec!(CODEC_TYPE_OPUS, "opus", "Opus")]
    }

    fn reset(&mut self) {
        self.inner.reset();
    }

    fn codec_params(&self) -> &CodecParameters {
        &self.params
    }

    fn decode(&mut self, packet: &Packet) -> SymphoniaResult<AudioBufferRef<'_>> {
        self.inner.decode(packet)
    }

    fn finalize(&mut self) -> FinalizeResult {
        self.inner.finalize()
    }

    fn last_decoded(&self) -> AudioBufferRef<'_> {
        self.inner.last_decoded()
    }
}

fn decode_shared(bytes: SharedAudioBytes) -> anyhow::Result<AudioDecoder> {
    let byte_len = bytes.len() as u64;
    Decoder::builder()
        .with_data(Cursor::new(bytes))
        .with_byte_len(byte_len)
        .with_seekable(true)
        .with_symphonia_decoder::<Mp4OpusDecoder>()
        .build()
        .map_err(|error| anyhow::anyhow!("failed to decode audio: {error}"))
}

#[cfg(test)]
fn decode_bytes(bytes: Vec<u8>) -> anyhow::Result<AudioDecoder> {
    decode_shared(Arc::from(bytes))
}

impl AudioInner {
    /// Construct the output device + player on first use — the load's
    /// deferral. The pause-BEFORE-append discipline: rodio starts a newly
    /// appended source immediately, so an append-then-pause would emit a
    /// sub-frame blip — exactly the unsolicited audio the paused-load
    /// contract exists to prevent.
    fn ensure_output(&mut self) {
        if self.player.is_some() {
            return;
        }
        let Some(source) = self.pending_source.take() else {
            return;
        };
        // Lazily initialize the audio output device.
        if self.device_sink.is_none() {
            let device_sink = match DeviceSinkBuilder::open_default_sink() {
                Ok(device_sink) => device_sink,
                Err(error) => {
                    // No output device (headless): the load stays usable —
                    // a pre-play seek parks as pending, `position()` still
                    // reports it, and the next play/seek retries the open.
                    log::warn!("hkask-media-widget: audio output unavailable: {error}");
                    self.pending_source = Some(source);
                    return;
                }
            };
            let mut device_sink = device_sink;
            device_sink.log_on_drop(false);
            self.device_sink = Some(device_sink);
        }
        let Some(device_sink) = self.device_sink.as_ref() else {
            self.pending_source = Some(source);
            return;
        };
        let mixer = device_sink.mixer();
        let player = rodio::Player::connect_new(mixer);
        // Keep application gain at rodio's unity default. The operating
        // system's default output device owns volume and mute.
        player.pause();
        player.append(source);
        // A fresh Player starts at rodio's default rate — apply the stored
        // rate so it never describes a player that was already replaced.
        player.set_speed(self.speed);
        // A pre-play seek (headless, or before the first toggle) lands on
        // the constructed player.
        if let Some(target) = self.pending_seek.take() {
            if let Err(error) = player.try_seek(wall_deadline(target, self.speed)) {
                log::warn!("hkask-media-widget: audio seek failed: {error}");
            }
        }
        self.player = Some(player);
    }

    fn execute(&mut self, command: AudioCommand, permit: &PlaybackPermit) -> anyhow::Result<()> {
        permit.ensure_work(command.work(self))?;
        match command {
            AudioCommand::Load(bytes) => self.load(bytes),
            AudioCommand::SetSpeed(rate) => {
                self.speed = rate;
                if let Some(player) = &self.player {
                    player.set_speed(rate);
                }
                Ok(())
            }
            AudioCommand::SetPlaying(desired) => {
                if desired {
                    // GI-125: if playback finished naturally, the rodio sink is
                    // empty with no parked decoder; re-arm from `source_bytes`
                    // before playing so clicking Play replays from the start.
                    if self.player.as_ref().is_some_and(|p| p.empty())
                        && self.pending_source.is_none()
                    {
                        self.stop();
                    }
                    self.ensure_output();
                }
                if let Some(player) = &self.player {
                    if desired {
                        player.play();
                    } else {
                        player.pause();
                    }
                }
                Ok(())
            }
            AudioCommand::Stop => {
                self.stop();
                Ok(())
            }
            AudioCommand::Seek(target) => self.seek(target),
        }
    }

    fn load(&mut self, bytes: SharedAudioBytes) -> anyhow::Result<()> {
        let source = decode_shared(bytes.clone())?;
        let duration = source.total_duration().unwrap_or(Duration::ZERO);

        // A fresh load replaces the players (pending or live) at rodio's
        // default 1× — the deferral applies the stored rate when the
        // player is constructed.
        self.player = None;
        self.pending_source = Some(source);
        self.source_bytes = Some(bytes);
        self.pending_seek = None;
        self.speed = 1.0;
        self.duration = duration;
        Ok(())
    }

    /// Stop playback and rewind to zero. The encoded source and parsed
    /// duration are retained and a fresh decoder is parked, so a following
    /// play replays from the start — Stop is a transport rewind, not an
    /// eject (the old code dropped `pending_source` and zeroed `duration`,
    /// leaving the next Play a silent no-op).
    fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            player.stop();
        }
        self.pending_seek = None;
        // A source that was never handed to a player is already parked at
        // zero; only re-decode after playback consumed it.
        if self.pending_source.is_none() {
            self.pending_source = self
                .source_bytes
                .as_ref()
                .and_then(|bytes| match decode_shared(bytes.clone()) {
                    Ok(source) => Some(source),
                    Err(error) => {
                        log::warn!(
                            "hkask-media-widget: failed to re-arm audio after stop: {error}"
                        );
                        None
                    }
                });
        }
    }

    fn seek(&mut self, target: SeekTarget) -> anyhow::Result<()> {
        let position = match target {
            SeekTarget::Absolute(position) => {
                if self.duration > Duration::ZERO {
                    position.min(self.duration)
                } else {
                    position
                }
            }
            SeekTarget::Fraction(fraction) => {
                self.clamped_seek_position(self.duration.as_secs_f64() * f64::from(fraction))?
            }
        };
        // If playback finished naturally, the rodio sink is empty; re-arm from
        // `source_bytes` before seeking so seeking after EOF works (GI-125).
        if self.player.as_ref().is_some_and(|p| p.empty()) && self.pending_source.is_none() {
            self.stop();
        }
        self.ensure_output();
        if let Some(player) = &self.player
            && let Err(error) = player.try_seek(wall_deadline(position, self.speed))
        {
            log::warn!("hkask-media-widget: audio seek failed: {error}");
        }
        if self.player.is_none() {
            // No output device (headless) — the seek parks as pending so
            // the position still reports it and the first play lands on
            // the target.
            self.pending_seek = Some(position);
        } else {
            self.pending_seek = None;
        }
        Ok(())
    }

    fn clamped_seek_position(&self, seconds: f64) -> anyhow::Result<Duration> {
        let seconds = if self.duration > Duration::ZERO {
            seconds.clamp(0.0, self.duration.as_secs_f64())
        } else {
            seconds.max(0.0)
        };
        Duration::try_from_secs_f64(seconds)
            .map_err(|error| anyhow::anyhow!("invalid audio seek target: {error}"))
    }

    fn freeze(&mut self) {
        self.budget_frozen = true;
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    fn resume_after_freeze(&mut self) {
        if !self.budget_frozen {
            return;
        }
        self.budget_frozen = false;
        if let Some(player) = &self.player {
            if self.desired_playing {
                player.play();
            } else {
                player.pause();
            }
        }
    }

    fn is_playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| !player.is_paused() && !player.empty())
    }

    fn position(&self) -> Duration {
        self.player
            .as_ref()
            // get_pos() is wall-equivalent under rodio's Speed wrapper
            // (media / rate) — scale back to media time so the transport
            // position and the transcript click-to-seek clock stay in media
            // seconds at any rate.
            .map(|player| media_elapsed(player.get_pos(), self.speed))
            // No player yet (headless, or nothing has played): a parked
            // pre-play seek still reports its target — the transport and
            // the transcript's follow-along read media seconds either way.
            .or_else(|| self.pending_seek)
            .unwrap_or(Duration::ZERO)
    }

    fn snapshot(&self) -> AudioSnapshot {
        AudioSnapshot {
            is_playing: self.is_playing(),
            position: self.position(),
            duration: self.duration,
        }
    }
}

impl AudioPlayer {
    pub fn new() -> Self {
        Self::with_budget(Arc::new(PlaybackBudget::default()))
    }

    pub fn with_budget(budget: Arc<PlaybackBudget>) -> Self {
        Self {
            inner: Mutex::new(AudioInner {
                device_sink: None,
                pending_source: None,
                source_bytes: None,
                pending_seek: None,
                player: None,
                duration: Duration::ZERO,
                speed: 1.0,
                commands: VecDeque::new(),
                desired_playing: false,
                budget_frozen: false,
                last_poll_charge: None,
            }),
            budget,
        }
    }

    /// Load audio from raw bytes WITHOUT starting playback — the widget's
    /// no-unsolicited-audio policy: audio assets load paused and the
    /// operator presses play. Stops any current playback. The output
    /// device and player are NOT constructed here — the load decodes and
    /// parses duration only, deferring the device to the first play/seek,
    /// so machines with no audio hardware (headless sessions, CI runners)
    /// can still load, read durations, and serve seek positions (the
    /// eager device open failed the whole load on CI's headless runners,
    /// reddening the panel's preview pin three consecutive runs,
    /// 2026-11-07).
    pub fn load_bytes_paused(&self, bytes: Vec<u8>) -> anyhow::Result<Option<Duration>> {
        self.submit(
            AudioCommand::Load(SharedAudioBytes::from(bytes)),
            Some(false),
        )
    }

    /// Set the playback rate. rodio applies it live (re-read every ~5 ms), so
    /// a mid-playback change takes effect without rebuilding the source.
    /// The rate is resampling — pitch scales with it.
    pub fn set_speed(&self, rate: f32) -> anyhow::Result<Option<Duration>> {
        self.submit(AudioCommand::SetSpeed(rate), None)
    }

    pub fn pause(&self) -> anyhow::Result<Option<Duration>> {
        self.submit(AudioCommand::SetPlaying(false), Some(false))
    }

    /// Whether the audio player has naturally drained to end-of-stream.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        let inner = self.inner.lock();
        !inner.budget_frozen
            && inner.pending_source.is_none()
            && inner.player.as_ref().is_some_and(|p| p.empty())
    }

    pub fn toggle(&self) -> anyhow::Result<Option<Duration>> {
        let mut inner = self.inner.lock();
        // Resolve against requested state, never rodio's budget-frozen state.
        // If playback finished naturally (sink empty, not budget-frozen),
        // clicking Play should replay rather than queueing a redundant Pause.
        let finished_naturally = !inner.budget_frozen
            && inner.pending_source.is_none()
            && inner.player.as_ref().is_some_and(|p| p.empty());
        let desired = if finished_naturally {
            true
        } else {
            !inner.desired_playing
        };
        self.submit_locked(&mut inner, AudioCommand::SetPlaying(desired), Some(desired))
    }

    /// Stop playback and rewind to zero. The encoded source and parsed
    /// duration are retained and a fresh decoder is parked, so a following
    /// `toggle()` replays from the start — Stop is a transport rewind, not an
    /// eject (the old code dropped `pending_source` and zeroed `duration`,
    /// leaving the next Play a silent no-op).
    pub fn stop(&self) -> anyhow::Result<Option<Duration>> {
        self.submit(AudioCommand::Stop, Some(false))
    }

    pub fn seek(&self, position: Duration) -> anyhow::Result<Option<Duration>> {
        self.submit(AudioCommand::Seek(SeekTarget::Absolute(position)), None)
    }

    pub fn seek_fraction(&self, fraction: f32) -> anyhow::Result<Option<Duration>> {
        if !fraction.is_finite() {
            return Ok(None);
        }
        self.submit(AudioCommand::Seek(SeekTarget::Fraction(fraction)), None)
    }

    /// Lifecycle suspension is a safety transition, not a queued playback
    /// command: hidden output stops even when the cooperative queue is full.
    pub(crate) fn suspend(&self) {
        let mut inner = self.inner.lock();
        inner.commands.clear();
        inner.desired_playing = false;
        inner.freeze();
    }

    pub(crate) fn poll(&self) -> anyhow::Result<AudioPoll> {
        let mut inner = self.inner.lock();
        if let Some(retry_after) = self.drain_commands_locked(&mut inner)? {
            return Ok(AudioPoll::RetryAfter(retry_after));
        }
        let now = self.budget.now();
        if inner
            .last_poll_charge
            .is_none_or(|last| now.saturating_duration_since(last) >= DISPLAY_POLL_INTERVAL)
        {
            if let Some(retry_after) =
                self.charge_locked(&mut inner, PlaybackWork::ForegroundEvent)?
            {
                return Ok(AudioPoll::RetryAfter(retry_after));
            }
            inner.last_poll_charge = Some(now);
        }
        inner.resume_after_freeze();
        Ok(AudioPoll::Snapshot(inner.snapshot()))
    }

    fn submit(
        &self,
        command: AudioCommand,
        desired_playing: Option<bool>,
    ) -> anyhow::Result<Option<Duration>> {
        let mut inner = self.inner.lock();
        self.submit_locked(&mut inner, command, desired_playing)
    }

    fn submit_locked(
        &self,
        inner: &mut AudioInner,
        command: AudioCommand,
        desired_playing: Option<bool>,
    ) -> anyhow::Result<Option<Duration>> {
        if inner.commands.len() >= AUDIO_COMMAND_QUEUE_LIMIT {
            return Err(anyhow::anyhow!(
                "audio command queue full ({AUDIO_COMMAND_QUEUE_LIMIT})"
            ));
        }
        if let Some(desired) = desired_playing {
            inner.desired_playing = desired;
        }
        inner.commands.push_back(command);
        if let Some(retry_after) = self.drain_commands_locked(inner)? {
            return Ok(Some(retry_after));
        }
        inner.resume_after_freeze();
        Ok(None)
    }

    fn drain_commands_locked(&self, inner: &mut AudioInner) -> anyhow::Result<Option<Duration>> {
        loop {
            let Some(work) = inner.commands.front().map(|command| command.work(inner)) else {
                return Ok(None);
            };
            let permit = match self.budget.admit(work) {
                Ok(permit) => permit,
                Err(PlaybackBudgetError::Exhausted { retry_after }) => {
                    inner.freeze();
                    return Ok(Some(retry_after));
                }
                Err(error) => return Err(error.into()),
            };
            let Some(command) = inner.commands.pop_front() else {
                return Ok(None);
            };
            if let Err(error) = inner.execute(command, &permit) {
                inner.commands.clear();
                if let Some(player) = &inner.player {
                    player.pause();
                }
                return Err(error);
            }
        }
    }

    fn charge_locked(
        &self,
        inner: &mut AudioInner,
        work: PlaybackWork,
    ) -> anyhow::Result<Option<Duration>> {
        match self.budget.charge(work) {
            Ok(()) => Ok(None),
            Err(PlaybackBudgetError::Exhausted { retry_after }) => {
                inner.freeze();
                Ok(Some(retry_after))
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn is_playing(&self) -> bool {
        self.inner.lock().is_playing()
    }

    pub(crate) fn has_pending_commands(&self) -> bool {
        let inner = self.inner.lock();
        !inner.commands.is_empty() || inner.budget_frozen
    }

    pub fn duration(&self) -> Duration {
        self.inner.lock().duration
    }

    pub fn position(&self) -> Duration {
        self.inner.lock().position()
    }
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        // Teardown must not re-decode: just stop the output. (The re-arm in
        // `stop()` exists for the transport, not for destruction.)
        if let Some(player) = self.inner.lock().player.take() {
            player.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use std::time::Instant;

    fn assert_completed(result: anyhow::Result<Option<Duration>>) {
        assert_eq!(result.expect("playback command completes"), None);
    }

    fn assert_retry(result: anyhow::Result<Option<Duration>>, retry_after: Duration) {
        assert_eq!(
            result.expect("playback command is retained"),
            Some(retry_after)
        );
    }

    fn poll_snapshot(player: &AudioPlayer) -> AudioSnapshot {
        match player.poll().expect("poll succeeds") {
            AudioPoll::Snapshot(snapshot) => snapshot,
            AudioPoll::RetryAfter(retry_after) => {
                panic!("unexpected poll retry: {retry_after:?}")
            }
        }
    }

    fn manual_budget(
        cap: u64,
        window: Duration,
        open_cost: u64,
        seek_cost: u64,
        now: &std::sync::Arc<StdMutex<Instant>>,
    ) -> Arc<PlaybackBudget> {
        let clock_now = std::sync::Arc::clone(now);
        Arc::new(
            PlaybackBudget::with_clock(
                PlaybackBudgetConfig {
                    cap,
                    window,
                    open_cost,
                    seek_cost,
                },
                move || *clock_now.lock().expect("test clock lock"),
            )
            .expect("valid test budget"),
        )
    }

    /// dcterms:identifier: `AudioPlayer::load_bytes_paused`
    /// expect: MP3, AAC/MP4, Ogg/Vorbis, FLAC, and Opus/MP4 fixtures each
    /// decode at least one sample through the shared player. [P1]
    #[test]
    fn transcript_audio_regression_formats_decode() {
        for filename in [
            "decode-sine.mp3",
            "decode-sine.m4a",
            "decode-sine.ogg",
            "decode-sine.flac",
            "decode-sine-opus.mp4",
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("test_data")
                .join(filename);
            let bytes = std::fs::read(&path).expect("read audio decode fixture");
            let mut source =
                decode_bytes(bytes).unwrap_or_else(|error| panic!("{filename}: {error}"));
            assert!(
                source.next().is_some(),
                "{filename}: decoder initialized but produced no samples"
            );
        }
    }

    /// The headless pin (2026-11-07, three consecutive CI reds on the
    /// panel's preview pin): loading audio must never require an audio
    /// output device. The eager device open inside `load_bytes_paused`
    /// failed the whole load on CI's headless runners — the run logs
    /// carry ALSA `cannot find card '0'` microseconds before the panel
    /// pin's "the fixture must load" gate fired — while every device-ful
    /// machine passed. The deferral contract is asserted structurally
    /// (the crate forbids unsafe code, so no in-process env games): after
    /// a load the output device and player are NOT constructed — the
    /// decoded source parks as pending, the duration parses, and a
    /// pre-play seek parks as pending with the position still reporting
    /// it. The deferred player construction at the first play/seek is
    /// exercised by the seek/speed/format suite, and the end-to-end
    /// headless receipt is the panel's preview pin under a broken
    /// ALSA_CONFIG_PATH from the shell (red before this fix, green
    /// after). GLOBAL_TEST_LOCK serializes the audio and video device
    /// families — the eager red run opens the device.
    #[test]
    fn audio_load_defers_the_output_device() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let player = AudioPlayer::new();
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-seek.wav"),
        )
        .expect("read the audio fixture");
        assert_completed(player.load_bytes_paused(bytes));
        {
            let inner = player.inner.lock();
            assert!(
                inner.device_sink.is_none(),
                "the load never opens the output device"
            );
            assert!(
                inner.player.is_none(),
                "the load never constructs the playback player"
            );
            assert!(
                inner.pending_source.is_some(),
                "the decoded source parks as pending"
            );
        }
        assert!(
            player.duration() > Duration::ZERO,
            "the duration parses without a device"
        );
        // A pre-play seek parks as pending: the position reports the
        // target without a device, and nothing plays.
        assert_completed(player.seek(Duration::from_millis(100)));
        // Rodio's cursor is floating-point-backed and can round by a
        // nanosecond. The contract is a reportable target, not bit-exact
        // equality with the device cursor.
        let residual = player.position().abs_diff(Duration::from_millis(100));
        assert!(
            residual <= Duration::from_micros(1),
            "a pre-play seek's position differs from its target by {residual:?}"
        );
        assert!(!player.is_playing());
    }

    /// Stop is a rewind, not an eject: the encoded source and parsed duration
    /// survive so the next toggle replays from zero. Regression: `stop()` used
    /// to drop `pending_source` and zero `duration`, leaving the following
    /// Play a silent no-op.
    #[test]
    fn stop_rearms_source_and_replay_resumes() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // This test owns stop/re-arm, not budget exhaustion. A sufficient
        // independent allowance keeps host speed from changing the result.
        let now = Arc::new(StdMutex::new(Instant::now()));
        let player =
            AudioPlayer::with_budget(manual_budget(64, Duration::from_secs(60), 8, 4, &now));
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-seek.wav"),
        )
        .expect("read the audio fixture");
        assert_completed(player.load_bytes_paused(bytes));
        let duration = player.duration();
        assert!(duration > Duration::ZERO);

        assert_completed(player.toggle()); // play
        assert_completed(player.stop());

        assert_eq!(
            player.duration(),
            duration,
            "stop keeps the parsed duration"
        );
        assert!(
            player.inner.lock().pending_source.is_some(),
            "stop re-parks a fresh decoder at zero"
        );
        assert!(
            player.inner.lock().player.is_none(),
            "stop drops the live player"
        );

        assert_completed(player.toggle()); // replay
        assert_eq!(player.duration(), duration, "replay keeps the duration");
        let inner = player.inner.lock();
        if let Some(rodio_player) = &inner.player {
            assert!(
                !rodio_player.is_paused(),
                "toggle after stop must resume playback"
            );
        } else {
            // Headless: no output device. The re-armed source must survive
            // the play attempt so a later device open can start it.
            assert!(
                inner.pending_source.is_some(),
                "a device-less replay keeps the re-armed source pending"
            );
        }
    }

    #[test]
    fn shared_budget_charges_open_and_commands() {
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(4, window, 2, 2, &now);
        let player = AudioPlayer::with_budget(Arc::clone(&budget));
        budget.charge(PlaybackWork::Command).expect("external work");
        budget.charge(PlaybackWork::Command).expect("external work");
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-seek.wav"),
        )
        .expect("read the audio fixture");

        assert_completed(player.load_bytes_paused(bytes));
        assert_retry(player.pause(), window);
        assert_eq!(player.inner.lock().commands.len(), 1);

        *now.lock().expect("test clock lock") = start + window;
        let snapshot = poll_snapshot(&player);
        assert!(!snapshot.is_playing);
        assert!(snapshot.duration > Duration::ZERO);
        assert!(player.inner.lock().commands.is_empty());
    }

    #[test]
    fn seek_retry_preserves_command_and_poll_snapshot() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(3, window, 1, 2, &now);
        let player = AudioPlayer::with_budget(Arc::clone(&budget));
        player.inner.lock().duration = Duration::from_secs(3);
        budget.charge(PlaybackWork::Command).expect("external work");
        budget.charge(PlaybackWork::Command).expect("external work");

        assert_retry(player.seek(Duration::from_millis(100)), window);
        {
            let inner = player.inner.lock();
            assert_eq!(inner.commands.len(), 1);
            assert_eq!(inner.pending_seek, None);
            assert!(inner.budget_frozen);
        }

        *now.lock().expect("test clock lock") = start + window;
        assert_eq!(
            poll_snapshot(&player),
            AudioSnapshot {
                is_playing: false,
                position: Duration::from_millis(100),
                duration: Duration::from_secs(3),
            }
        );
        let inner = player.inner.lock();
        assert!(inner.commands.is_empty());
        assert!(!inner.budget_frozen);
    }

    #[test]
    fn rapid_toggles_keep_desired_state_across_freeze() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(3, window, 1, 1, &now);
        let player = AudioPlayer::with_budget(Arc::clone(&budget));
        assert_completed(player.toggle());
        budget.charge(PlaybackWork::Command).expect("external work");
        budget.charge(PlaybackWork::Command).expect("external work");

        assert_retry(player.toggle(), window);
        assert_retry(player.toggle(), window);
        {
            let inner = player.inner.lock();
            assert!(inner.desired_playing);
            assert!(inner.budget_frozen);
            assert_eq!(inner.commands.len(), 2);
            assert!(matches!(
                inner.commands.front(),
                Some(AudioCommand::SetPlaying(false))
            ));
            assert!(matches!(
                inner.commands.back(),
                Some(AudioCommand::SetPlaying(true))
            ));
        }

        *now.lock().expect("test clock lock") = start + window;
        let _snapshot = poll_snapshot(&player);
        let inner = player.inner.lock();
        assert!(inner.desired_playing);
        assert!(!inner.budget_frozen);
        assert!(inner.commands.is_empty());
    }

    #[test]
    fn poll_charges_at_display_cadence_not_every_wakeup() {
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, 1, 1, &now);
        let player = AudioPlayer::with_budget(budget);

        let first = poll_snapshot(&player);
        assert_eq!(poll_snapshot(&player), first, "same-instant wakeup is idle");

        *now.lock().expect("test clock lock") = start + DISPLAY_POLL_INTERVAL;
        match player.poll().expect("cadence charge is evaluated") {
            AudioPoll::RetryAfter(retry_after) => {
                assert_eq!(retry_after, window - DISPLAY_POLL_INTERVAL)
            }
            AudioPoll::Snapshot(_) => panic!("the cadence charge must be enforced"),
        }

        *now.lock().expect("test clock lock") = start + window;
        assert_eq!(poll_snapshot(&player), first, "refill resumes polling");
    }

    #[test]
    fn output_open_and_rearm_require_open_permit() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(3, window, 2, 2, &now);
        let player = AudioPlayer::with_budget(Arc::clone(&budget));
        let bytes = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-seek.wav"),
        )
        .expect("read the audio fixture");
        assert_completed(player.load_bytes_paused(bytes));

        assert_retry(player.toggle(), window);
        {
            let inner = player.inner.lock();
            assert!(
                inner.player.is_none(),
                "unauthorized output open did no work"
            );
            assert!(inner.device_sink.is_none());
            assert_eq!(inner.commands.len(), 1);
        }

        *now.lock().expect("test clock lock") = start + window;
        let _ = poll_snapshot(&player);
        {
            let inner = player.inner.lock();
            assert!(inner.player.is_some(), "admitted output open completed");
            assert!(inner.commands.is_empty());
        }

        *now.lock().expect("test clock lock") = start + window + window;
        budget.charge(PlaybackWork::Command).expect("external work");
        budget.charge(PlaybackWork::Command).expect("external work");
        assert_retry(player.stop(), window);
        {
            let inner = player.inner.lock();
            assert!(
                inner.player.is_some(),
                "unauthorized stop did not mutate output"
            );
            assert_eq!(inner.commands.len(), 1);
        }

        *now.lock().expect("test clock lock") = start + window + window + window;
        let _ = poll_snapshot(&player);
        let inner = player.inner.lock();
        assert!(inner.player.is_none());
        assert!(
            inner.pending_source.is_some(),
            "admitted stop re-armed the source"
        );
        assert!(inner.commands.is_empty());
    }

    #[test]
    fn command_queue_bound_is_visible() {
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, 1, 1, &now);
        let player = AudioPlayer::with_budget(Arc::clone(&budget));
        budget.charge(PlaybackWork::Command).expect("external work");

        for _ in 0..AUDIO_COMMAND_QUEUE_LIMIT {
            assert_retry(player.set_speed(1.0), window);
        }
        let error = player.set_speed(1.0).expect_err("queue bound is enforced");
        assert!(error.to_string().contains("queue full"));
        let inner = player.inner.lock();
        assert_eq!(inner.commands.len(), AUDIO_COMMAND_QUEUE_LIMIT);
        assert_eq!(inner.speed, 1.0);
        drop(inner);

        for step in 1..=AUDIO_COMMAND_QUEUE_LIMIT {
            *now.lock().expect("test clock lock") = start + window * step as u32;
            assert!(matches!(player.poll(), Ok(AudioPoll::RetryAfter(_))));
            assert_eq!(
                player.inner.lock().commands.len(),
                AUDIO_COMMAND_QUEUE_LIMIT - step,
                "each refill admits exactly one retained command"
            );
        }
        *now.lock().expect("test clock lock") =
            start + window * (AUDIO_COMMAND_QUEUE_LIMIT as u32 + 1);
        let _ = poll_snapshot(&player);
        let inner = player.inner.lock();
        assert!(inner.commands.is_empty(), "refill drains the retained FIFO");
        assert!(!inner.budget_frozen);
    }

    #[test]
    fn seek_forms_clamp_and_ignore_non_finite_inputs() {
        let _guard = crate::media_widget::tests::GLOBAL_TEST_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let now = std::sync::Arc::new(StdMutex::new(Instant::now()));
        let start = *now.lock().expect("test clock lock");
        let window = Duration::from_millis(10);
        let budget = manual_budget(1, window, 1, 1, &now);
        let player = AudioPlayer::with_budget(budget);
        player.inner.lock().duration = Duration::from_secs(2);

        assert_completed(player.seek_fraction(2.0));
        assert_eq!(player.position(), Duration::from_secs(2));
        assert_completed(player.seek_fraction(f32::NAN));
        assert_completed(player.seek_fraction(f32::INFINITY));
        assert_eq!(player.position(), Duration::from_secs(2));

        *now.lock().expect("test clock lock") = start + window;
        assert_completed(player.seek(Duration::ZERO));
        assert_eq!(player.position(), Duration::ZERO);
        *now.lock().expect("test clock lock") = start + window + window;
        assert_completed(player.seek(Duration::from_secs(99)));
        assert_eq!(player.position(), Duration::from_secs(2));
        assert!(player.inner.lock().commands.is_empty());
    }
}
