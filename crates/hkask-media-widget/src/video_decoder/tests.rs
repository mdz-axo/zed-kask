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
    assert_eq!(budget.remaining_for_test(), 6);
    budget.charge(PlaybackWork::Seek).expect("seek charge");
    assert_eq!(budget.remaining_for_test(), 3);
    budget
        .charge(PlaybackWork::Command)
        .expect("command charge");
    budget
        .charge(PlaybackWork::AudioResample)
        .expect("audio charge");
    budget
        .charge(PlaybackWork::FrameCopy)
        .expect("video charge");
    assert_eq!(budget.remaining_for_test(), 0);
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
    assert_eq!(budget.remaining_for_test(), 1);

    worker.player.state = PlaybackState::Playing;
    worker
        .player
        .timeline
        .rebase(Duration::from_millis(100), start, true);
    worker.advance();
    assert_eq!(
        budget.remaining_for_test(),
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
    assert_eq!(budget.remaining_for_test(), 0);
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
    assert_eq!(budget.remaining_for_test(), 10);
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
    let mut widget = widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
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
    let mut widget = widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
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
    let mut widget = widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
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

    assert_eq!(budget.remaining_for_test(), 1);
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
    let mut widget = widget_player_for_test(Arc::clone(&budget), commands, events, frames.clone());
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
    let VideoWorkerCommand::Work(pending) = admitted_command(&budget, VideoCommand::Play) else {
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
    assert_eq!(budget.remaining_for_test(), 0);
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
    assert_eq!(budget.remaining_for_test(), 0);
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
            *now.lock().expect("test clock lock") = start + Duration::from_millis(10 * *next_step);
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
        ffmpeg_impl::canonical_http_url("http://example.com\\@127.0.0.1:18081/redir").as_deref(),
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
    let common_origin = stream_start_time(&path, "audio").min(stream_start_time(&path, "video"));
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
    let path =
        timestamp_discontinuity_fixture(dir.path(), "midstream-overlap.mkv", "0.2", "0.2", "-0.1");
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
    assert!(decoder.audio_covered_until().expect("covered gap time") <= Duration::from_millis(400));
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

/// Serve static byte payloads over loopback HTTP/1.1 with `Range` support so
/// FFmpeg can open split video + audio streams deterministically without
/// touching the network.
#[cfg(feature = "video")]
fn spawn_split_stream_fixture(
    video_bytes: Vec<u8>,
    audio_bytes: Vec<u8>,
) -> (
    String,
    String,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read as _, Write as _};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind split-stream fixture");
    listener
        .set_nonblocking(true)
        .expect("nonblocking split-stream fixture");
    let addr = listener.local_addr().expect("split-stream fixture addr");
    let stop = Arc::new(AtomicBool::new(false));
    let stop_thread = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !stop_thread.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut req_buf = [0u8; 4096];
                    let Ok(n) = stream.read(&mut req_buf) else {
                        continue;
                    };
                    let req = String::from_utf8_lossy(&req_buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("");
                    let body: &[u8] = match path {
                        "/video.mp4" => &video_bytes,
                        "/audio.mp4" => &audio_bytes,
                        _ => {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                            continue;
                        }
                    };
                    let total = body.len();
                    let range = req.lines().find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        if !k.trim().eq_ignore_ascii_case("range") {
                            return None;
                        }
                        let spec = v.trim().strip_prefix("bytes=")?;
                        let (start_s, end_s) = spec.split_once('-')?;
                        let start: usize = start_s.parse().ok()?;
                        let end: usize = if end_s.is_empty() {
                            total.saturating_sub(1)
                        } else {
                            end_s.parse::<usize>().ok()?.min(total.saturating_sub(1))
                        };
                        (start <= end && start < total).then_some((start, end))
                    });
                    if let Some((start, end)) = range {
                        let slice = &body[start..=end];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(slice);
                    } else {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    (
        format!("http://{addr}/video.mp4"),
        format!("http://{addr}/audio.mp4"),
        stop,
        handle,
    )
}

#[cfg(feature = "video")]
fn assert_split_stream_plays_with_audio(video_url: &str, audio_url: Option<&str>) {
    let mut player = test_video_player();
    let poster = player
        .open_stream(video_url, audio_url)
        .expect("open split stream inputs");
    assert!(poster.width > 0 && poster.height > 0);
    assert!(player.has_audio(), "audio pipeline must be live");
    player.play();
    let _ = player.advance_and_decode().expect("pump initial audio");
    std::thread::sleep(Duration::from_millis(300));
    let mut decoded_after_play = false;
    for _ in 0..5 {
        if let Some(frame) = player.advance_and_decode().expect("advance").into_frame() {
            assert!(frame.width > 0 && frame.height > 0);
            decoded_after_play = true;
        }
    }
    assert!(
        decoded_after_play,
        "at least one subsequent frame must decode after play()"
    );
    assert!(
        player.position() > Duration::from_millis(50),
        "the shared timeline must advance with consumed streamed audio"
    );
}

/// Deterministic split video + audio streaming capability test over loopback
/// HTTP: exercises `open_stream(&video, Some(&audio))`, frame decoding, and
/// live audio output without hardcoding or contacting any third-party host.
#[cfg(feature = "video")]
#[test]
fn streams_split_video_and_audio_over_local_http() {
    use std::sync::atomic::Ordering;

    let video_bytes = std::fs::read(playback_fixture()).expect("read video fixture");
    let audio_bytes = std::fs::read(opus_fixture()).expect("read audio fixture");
    let (video_url, audio_url, stop, handle) = spawn_split_stream_fixture(video_bytes, audio_bytes);

    assert_split_stream_plays_with_audio(&video_url, Some(&audio_url));

    stop.store(true, Ordering::Relaxed);
    let _ = handle.join();
}

/// Live-platform end-to-end streaming smoke test: resolves an operator-supplied
/// or dynamically discovered URL (`HKASK_LIVE_STREAM_URL`) to its DASH pair,
/// opens both inputs, decodes video, and verifies audio-driven timeline
/// advancement. No static third-party video URL is hardcoded in the repository.
///
/// Run explicitly with:
/// `HKASK_LIVE_STREAM_URL=<url> cargo test -p hkask-media-widget -- --ignored streams_live_platform_video_with_audio_end_to_end`
#[cfg(feature = "video")]
#[gpui::test]
#[ignore = "requires network + operator-supplied HKASK_LIVE_STREAM_URL"]
async fn streams_live_platform_video_with_audio_end_to_end(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let executor = cx.background_executor.clone();
    let url = std::env::var("HKASK_LIVE_STREAM_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect(
            "set HKASK_LIVE_STREAM_URL to a discovered or operator-chosen video URL before running this live smoke test",
        );
    let stream_urls = crate::streaming::resolve_stream_urls_with_height(
        &url,
        crate::streaming::DEFAULT_STREAM_MAX_HEIGHT,
        &executor,
    )
    .await
    .expect("resolve");
    assert!(
        stream_urls.audio.is_some(),
        "DASH source must resolve a separate audio URL — a video-only URL would play silent"
    );

    assert_split_stream_plays_with_audio(&stream_urls.video, stream_urls.audio.as_deref());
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
