//! Non-blocking widget video player adapter, latest-frame mailbox, and
//! dedicated decode worker thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::playback_budget::{PlaybackBudget, PlaybackBudgetError, PlaybackPermit, PlaybackWork};
use super::{DECODE_POLL_INTERVAL, DecodedFrame, PlaybackAdvance, PlaybackState, VideoPlayer};

/// Non-blocking widget adapter. A dedicated thread owns the FFmpeg/rodio
/// engine; GPUI sends controls and drains already-produced updates.
pub(crate) struct WidgetVideoPlayer {
    pub(super) budget: Arc<PlaybackBudget>,
    pub(super) commands: std::sync::mpsc::Sender<VideoWorkerCommand>,
    pub(super) pending_commands: std::collections::VecDeque<VideoCommand>,
    pub(super) retry_after: Option<Duration>,
    pub(super) foreground_retry: Option<Duration>,
    pub(super) freeze_sent: bool,
    pub(super) events: std::sync::mpsc::Receiver<VideoWorkerEvent>,
    pub(super) frames: LatestFrameMailbox,
    pub(super) state: PlaybackState,
    pub(super) position: Duration,
    pub(super) duration: Duration,
    pub(super) pending_error: Option<String>,
    pub(super) pending_event: Option<VideoWorkerEvent>,
    pub(super) pending_transport_acks: usize,
    pub(super) generation: u64,
    pub(super) last_transport_sequence: u64,
    pub(super) last_frame_sequence: u64,
    pub(super) worker_disconnected_reported: bool,
    /// Set before a command that must interrupt a blocking FFmpeg open/read
    /// in the worker; the worker clears it when it handles the command.
    pub(super) cancel: Arc<AtomicBool>,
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
    pub(super) fn has_opened(&self) -> bool {
        self.events.contains(&VideoPlaybackEvent::Opened)
    }

    #[cfg(feature = "video")]
    pub(super) fn has_completed(&self) -> bool {
        self.events.contains(&VideoPlaybackEvent::Completed)
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.events.iter().find_map(|event| match event {
            VideoPlaybackEvent::Failed(error) => Some(error.as_str()),
            VideoPlaybackEvent::Opened
            | VideoPlaybackEvent::Seeked
            | VideoPlaybackEvent::Completed => None,
        })
    }
}

pub(super) const COMMAND_QUEUE_LIMIT: usize = 16;

pub(super) enum VideoCommand {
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
    pub(super) fn work(&self) -> PlaybackWork {
        match self {
            Self::OpenLocal { .. } | Self::OpenStream { .. } => PlaybackWork::Open,
            Self::Seek { .. } | Self::Stop { .. } | Self::Restart => PlaybackWork::Seek,
            _ => PlaybackWork::Command,
        }
    }
}

pub(super) struct AdmittedVideoCommand {
    pub(super) command: VideoCommand,
    pub(super) permit: PlaybackPermit,
}

/// Paid playback work is distinct from lifecycle messages, which must remain
/// able to stop output during exhaustion or teardown.
pub(super) enum VideoWorkerCommand {
    Work(AdmittedVideoCommand),
    BudgetSuspend,
    Suspend { generation: u64 },
    Shutdown,
}

pub(super) enum VideoWorkerEvent {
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
    pub(super) fn sequence(&self) -> u64 {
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
pub(super) struct VideoSnapshot {
    pub(super) state: PlaybackState,
    pub(super) position: Duration,
    pub(super) duration: Duration,
}

pub(super) struct PendingPublication {
    pub(super) frame: Option<DecodedFrame>,
    pub(super) snapshot: VideoSnapshot,
}

impl VideoSnapshot {
    pub(super) fn from_player(player: &VideoPlayer) -> Self {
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
pub(super) struct LatestFrameMailbox {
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

pub(super) struct LatestFrameUpdate {
    pub(super) frame: Option<DecodedFrame>,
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
    pub(super) fn publish(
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

    pub(super) fn has_update(&self) -> bool {
        self.state.lock().snapshot.is_some()
    }

    pub(super) fn set_delivery_backpressure(&self, enabled: bool) {
        self.state.lock().delivery_backpressure = enabled;
    }

    fn waits_for_consumer(&self) -> bool {
        let state = self.state.lock();
        state.delivery_backpressure && state.frame.is_some()
    }

    pub(super) fn take(&self) -> Option<LatestFrameUpdate> {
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

    pub(super) fn record_consumed(&self, frame: &DecodedFrame) {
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

    pub(super) fn invalidate(&self, generation: u64) {
        let mut state = self.state.lock();
        state.frame = None;
        state.snapshot = None;
        state.generation = generation;
        state.stats.pending_frames = 0;
    }

    #[cfg(any(test, feature = "bench-support"))]
    pub(super) fn stats(&self) -> VideoDeliveryStats {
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
    pub fn is_finished(&self) -> bool {
        self.state == PlaybackState::Finished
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
    pub(super) fn flush_commands(&mut self) -> bool {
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
pub(super) enum WorkerControl {
    Continue,
    Shutdown,
}

pub(super) struct VideoWorker {
    budget: Arc<PlaybackBudget>,
    pub(super) player: VideoPlayer,
    events: std::sync::mpsc::Sender<VideoWorkerEvent>,
    frames: LatestFrameMailbox,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) generation: u64,
    completed_generation: Option<u64>,
    pub(super) sequence: u64,
    pub(super) pending_commands: std::collections::VecDeque<AdmittedVideoCommand>,
    pub(super) pending_publications: std::collections::VecDeque<PendingPublication>,
    pub(super) tick_retry_at: Option<Instant>,
}

impl VideoWorker {
    pub(super) fn new(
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

    pub(super) fn enqueue_command(&mut self, command: VideoWorkerCommand) -> WorkerControl {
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

    pub(super) fn retry(&mut self) -> WorkerControl {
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

    pub(super) fn advance(&mut self) -> WorkerControl {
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
    pub(super) fn publish_oldest(&mut self) -> WorkerControl {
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

    pub(super) fn next_retry_at(&self) -> Option<Instant> {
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

pub(super) fn run_video_worker(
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
