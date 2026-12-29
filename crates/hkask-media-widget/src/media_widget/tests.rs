use super::*;
use crate::media_ref::MediaBlockBody;
#[cfg(feature = "video")]
use gpui::VisualContext;
use gpui::{AppContext, TestAppContext};
use std::sync::{Arc, Mutex};

async fn wait_until(
    cx: &mut TestAppContext,
    widget: &Entity<MediaWidget>,
    timeout: Duration,
    predicate: impl Fn(&MediaWidget) -> bool,
) {
    let deadline = Instant::now() + timeout;
    while widget.read_with(cx, |widget, _| predicate(widget)) && Instant::now() < deadline {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
}

/// expect: Remote media redirects are rejected before an unvalidated destination is loaded.
/// [P1] Motivating: a public URL cannot redirect the widget into a private network.
#[test]
fn remote_media_redirect_is_visible_and_not_followed() -> anyhow::Result<()> {
    let client = http_client::FakeHttpClient::create(|request| async move {
        assert_eq!(request.uri().host(), Some("93.184.216.34"));
        Ok(http_client::Response::builder()
            .status(http_client::StatusCode::FOUND)
            .header("location", "http://127.0.0.1/private.png")
            .body(AsyncBody::default())?)
    });
    let error = futures::executor::block_on(fetch_remote_media(
        client,
        "https://93.184.216.34/public.png".to_string(),
    ))
    .expect_err("redirect must be rejected");
    assert!(error.contains("redirects are rejected"));
    Ok(())
}

/// Serializes tests that mutate the process-global `ToolInvoker`, and
/// every test that opens the default audio output device — without this
/// lock, parallel invoker tests observe each other's invoker and
/// intermittently fail with "invoker not wired" even when the test wired
/// a mock, and parallel device opens race each other's
/// playback/position timing (observed flaky under local parallel
/// execution 2026-10-26; CI runs this suite serially with a consuming
/// null sink). Shared with the video_decoder device tests via
/// `pub(crate)` — one serialization domain, one lock.
pub(crate) static GLOBAL_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A `MockToolInvoker` whose calls and canned result are configurable.
struct MockToolInvoker {
    calls: Mutex<Vec<(String, String, serde_json::Value)>>,
    result: Mutex<Result<String, hkask_tool_invoker::InvokeError>>,
}

impl hkask_tool_invoker::ToolInvoker for MockToolInvoker {
    fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).push((
            server.to_string(),
            tool.to_string(),
            args,
        ));
        let outcome = self
            .result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Task::ready(outcome)
    }
}

/// RAII guard that restores the tool-invoker global to `None` on drop so a
/// test failure cannot leak a mock into sibling tests.
struct InvokerGuard;
impl Drop for InvokerGuard {
    fn drop(&mut self) {
        hkask_tool_invoker::set_tool_invoker(None);
    }
}

fn video_fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-lifecycle.mp4")
}

fn audio_fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-seek.wav")
}

/// A 2s video WITH an audio stream — exercises the shared timeline with
/// a live audio output cursor.
#[cfg(feature = "video")]
fn video_with_audio_fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-opus.mp4")
}

struct RetryStorage {
    attempts: std::sync::atomic::AtomicUsize,
}

impl MediaStorage for RetryStorage {
    fn resolve(&self, _reference: &MediaRef) -> anyhow::Result<ResolvedMedia> {
        if self
            .attempts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            == 0
        {
            anyhow::bail!("transient storage failure")
        }
        // The retry must complete synchronously: local bytes decode
        // in-process, so no background fetch task can set the error
        // after the test's load call returns. (A remote URL here made
        // the test timing-dependent — the fetch failure could land
        // inside the parking window and re-set the error.)
        Ok(ResolvedMedia {
            kind: MediaKind::Image,
            path: None,
            bytes: Some(RETRY_IMAGE_BYTES.to_vec()),
            url: None,
        })
    }
}

/// A minimal valid 1x1 PNG — the retry fixture's successful payload.
const RETRY_IMAGE_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x62, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

#[gpui::test]
async fn audio_budget_retry_preserves_visible_transport(cx: &mut TestAppContext) {
    let reference = MediaRef::new(SharedString::from("audio.wav"), MediaKind::Audio);
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock_now = Arc::clone(&now);
    let budget = Arc::new(
        PlaybackBudget::with_clock(
            crate::video_decoder::PlaybackBudgetConfig {
                cap: 1,
                window: Duration::from_secs(60),
                open_cost: 1,
                seek_cost: 1,
            },
            move || *clock_now.lock().expect("test clock lock"),
        )
        .expect("valid test budget"),
    );
    budget
        .charge(crate::video_decoder::PlaybackWork::Command)
        .expect("spend the allowance");
    let previous = TransportState {
        is_playing: true,
        position: Duration::from_secs(12),
        duration: Duration::from_secs(34),
        is_loading: false,
        speed: 1.0,
    };

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.playback_budget = Arc::clone(&budget);
            widget.audio_player = Some(Arc::new(AudioPlayer::with_budget(Arc::clone(&budget))));
            widget.last_transport = Some(previous);
            assert!(widget.tick_playback(Duration::ZERO, cx));
        })
    });

    assert_eq!(
        widget.read_with(cx, |widget, _| widget.last_transport),
        Some(previous)
    );
}

/// expect: Pause and Stop update the visible transport state in the same event turn.
/// [P1] Motivating: controls never display playback state that the child player has already left.
/// pre: a video is loaded and playing.
/// post: pause publishes not-playing immediately; stop publishes not-playing at position zero immediately.
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn pause_and_stop_synchronize_transport_immediately(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));

    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.current_frame.is_none()
    })
    .await;

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    let play_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !widget.read_with(cx, |widget, _cx| {
        widget.last_transport.is_some_and(|state| state.is_playing)
    }) && std::time::Instant::now() < play_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.last_transport.is_some_and(|state| state.is_playing)
    }));

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.last_transport.is_some_and(|state| !state.is_playing)
    }));

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    let replay_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !widget.read_with(cx, |widget, _cx| {
        widget.last_transport.is_some_and(|state| state.is_playing)
    }) && std::time::Instant::now() < replay_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.last_transport.is_some_and(|state| state.is_playing)
    }));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::Stop, cx)
        })
    });
    assert!(widget.read_with(cx, |widget, _cx| {
        widget
            .last_transport
            .is_some_and(|state| !state.is_playing && state.position == Duration::ZERO)
    }));
}

/// expect: Hiding a widget cancels an in-flight remote resolution and stale completion cannot restart polling.
/// [P1] Motivating: hidden media remains quiescent even when an earlier request completes later.
/// pre: remote video resolution owns an in-flight task.
/// post: suspension drops the task, clears loading, and completion cannot start playback polling.
#[gpui::test]
async fn suspend_cancels_in_flight_remote_video_resolution(cx: &mut TestAppContext) {
    let reference = MediaRef::new(
        SharedString::from("https://example.invalid/video.mp4"),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    assert!(widget.read_with(cx, |widget, _cx| widget.video_load_task.is_some()));

    cx.update(|cx| widget.update(cx, |widget, cx| widget.suspend(cx)));
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.video_load_task.is_none() && !widget.video_loading && !widget.playback_loop_active
    }));

    cx.run_until_parked();
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.suspended && !widget.playback_loop_active
    }));
}

/// expect: A visible embedding can restart a local video load cancelled by suspension.
/// [P1] Motivating: Shared panel/inline ownership must not strand controls at Loading/0:00.
#[cfg(feature = "video")]
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn activate_restarts_suspended_local_video_load(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.load(cx);
            widget.suspend(cx);
            widget.activate(cx);
        })
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    // Wait for BOTH completion signals: the first decoded frame AND the
    // transport state's settled sync — they land on different ticks (the
    // frame arrives from the decode worker; `last_transport` syncs on
    // the playback loop). Waiting only for the frame left a race where
    // the state assert read a still-loading transport under parallel
    // device contention (observed flaky 2026-10-26: 2 of 6 local
    // parallel runs; CI runs this suite serially).
    while widget.read_with(cx, |widget, _cx| {
        widget.current_frame.is_none()
            || !widget.last_transport.is_some_and(|state| {
                !state.is_loading && !state.is_playing && !state.duration.is_zero()
            })
    }) && std::time::Instant::now() < deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    cx.run_until_parked();

    let state = widget.read_with(cx, |widget, _cx| widget.last_transport);
    assert!(widget.read_with(cx, |widget, _cx| widget.current_frame.is_some()));
    assert!(state.is_some_and(|state| {
        !state.is_loading && !state.is_playing && !state.duration.is_zero()
    }));
}

/// expect: A shared player suspends active work when renderer heartbeats stop.
/// [P1] Motivating: Bounded strong ownership must never reintroduce offscreen audio or polling.
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn stale_visibility_heartbeat_suspends_playback(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.load(cx);
            widget.mark_visible(cx);
        })
    });
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.current_frame.is_none()
    })
    .await;
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx);
            widget.last_visible_at = Instant::now() - VISIBILITY_GRACE - Duration::from_millis(1);
            assert!(!widget.tick_playback(Duration::from_millis(33), cx));
        })
    });
    assert!(widget.read_with(cx, |widget, _cx| {
        widget.is_suspended() && !widget.playback_loop_active
    }));
}

/// expect: Retrying a failed media load removes the old visible failure and successful completion stays clear.
/// [P1] Motivating: recovered media is not obscured by stale failure state.
/// pre: the first storage attempt fails and the second succeeds.
/// post: the first cause is visible; after retry the widget error is absent.
#[gpui::test]
async fn successful_retry_clears_prior_visible_error(cx: &mut TestAppContext) {
    let storage = Arc::new(RetryStorage {
        attempts: std::sync::atomic::AtomicUsize::new(0),
    });
    let reference = MediaRef::new(SharedString::from("retry.png"), MediaKind::Image);
    let widget =
        cx.update(|cx| cx.new(|cx| MediaWidget::with_storage(reference, storage.clone(), cx)));

    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    assert_eq!(
        widget.read_with(cx, |widget, _cx| widget
            .error
            .as_ref()
            .map(ToString::to_string)),
        Some("transient storage failure".to_string())
    );

    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    assert!(widget.read_with(cx, |widget, _cx| widget.error.is_none()));
    cx.run_until_parked();
    assert!(widget.read_with(cx, |widget, _cx| widget.error.is_none()));
}

/// expect: A missing image or SVG reports the original path-resolution cause in the widget.
/// [P1] Motivating: a broken visual asset is diagnosable where the empty widget would appear.
/// pre: PathMediaStorage receives a nonexistent local image or SVG path.
/// post: the visible widget error preserves the requested path and filesystem cause.
#[gpui::test]
async fn missing_image_and_svg_surface_path_storage_cause(cx: &mut TestAppContext) {
    for (kind, path) in [
        (MediaKind::Image, "/definitely/missing/hkask-image.png"),
        (MediaKind::Svg, "/definitely/missing/hkask-image.svg"),
    ] {
        let reference = MediaRef::new(SharedString::from(path), kind);
        let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
        cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
        let error = widget
            .read_with(cx, |widget, _cx| {
                widget.error.as_ref().map(ToString::to_string)
            })
            .expect("missing path must be visible");
        assert!(error.contains(&format!("media file not found: {path}")));
        assert!(error.contains("No such file or directory"));
    }
}

/// expect: A loaded video displays a poster frame without polling until
/// the operator presses Play, and hiding it suspends playback and polling.
/// [P1] Motivating: media is inspectable without autoplay or idle work.
/// pre: the video fixture is present and decodable.
/// post: load is paused with a frame; play owns one task; suspend pauses the player and owns none.
/// [P2] Constraining: loading never produces unsolicited audio.
#[cfg(feature = "video")]
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn video_loads_first_frame_paused_and_polls_only_while_playing(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));

    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    let poster_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while widget.read_with(cx, |widget, _cx| {
        widget.current_frame.is_none() || widget.playback_loop_active
    }) && std::time::Instant::now() < poster_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    cx.run_until_parked();
    let (has_frame, is_playing, has_task, error) = widget.read_with(cx, |widget, _cx| {
        (
            widget.current_frame.is_some(),
            widget
                .video_player
                .as_ref()
                .is_some_and(WidgetVideoPlayer::is_playing),
            widget.playback_loop_active,
            widget.error.clone(),
        )
    });
    assert!(has_frame, "load installs the poster frame; error={error:?}");
    assert!(!is_playing, "load remains paused");
    assert!(!has_task, "paused media has no polling task");

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    assert!(
        widget.read_with(cx, |widget, _cx| widget.playback_loop_active),
        "Play starts polling"
    );

    cx.update(|cx| widget.update(cx, |widget, cx| widget.suspend(cx)));
    let (is_playing, has_task) = widget.read_with(cx, |widget, _cx| {
        (
            widget
                .video_player
                .as_ref()
                .is_some_and(WidgetVideoPlayer::is_playing),
            widget.playback_loop_active,
        )
    });
    assert!(!is_playing, "suspension pauses video and its audio clock");
    assert!(!has_task, "suspension cancels polling");

    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::Seek(5.0 / 6.0), cx)
        })
    });
    let seek_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while widget.read_with(cx, |widget, _cx| {
        widget
            .video_player
            .as_ref()
            .and_then(|player| player.delivery_stats().last_consumed_pts_ms)
            != Some(500)
    }) && std::time::Instant::now() < seek_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert_eq!(
        widget.read_with(cx, |widget, _cx| {
            widget
                .video_player
                .as_ref()
                .and_then(|player| player.delivery_stats().last_consumed_pts_ms)
        }),
        Some(500),
        "paused seek restarts polling until the sought frame is visible"
    );
    assert!(
        !widget.read_with(cx, |widget, _cx| widget.playback_loop_active),
        "paused seek polling stops after delivering the frame"
    );
}

#[gpui::test]
async fn rejected_open_surfaces_disconnect_without_loading(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.video_player =
                Some(crate::video_decoder::tests::disconnected_widget_player_for_test());
            widget.load(cx);
        })
    });

    let error = widget.read_with(cx, |widget, _cx| widget.error.clone());
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("stopped unexpectedly")),
        "rejected open must surface its terminal error: {error:?}"
    );
    assert!(!widget.read_with(cx, |widget, _cx| widget.video_loading));
    assert!(!widget.read_with(cx, |widget, _cx| widget.playback_loop_active));
}

/// expect: A fatal video-source failure is visible once and closes polling.
/// [P1] Motivating: broken media is diagnosable without a warning storm.
/// pre: the source cannot be opened as video.
/// post: one stable widget error remains and playback polling is inactive.
#[gpui::test]
async fn fatal_video_failure_surfaces_once_and_stops_polling(cx: &mut TestAppContext) {
    let reference = MediaRef::new(
        SharedString::from("/definitely/missing/hkask-video.mp4"),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));

    let error_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while widget.read_with(cx, |widget, _cx| widget.error.is_none())
        && std::time::Instant::now() < error_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }

    let first_error = widget
        .read_with(cx, |widget, _cx| widget.error.clone())
        .expect("fatal open failure is visible");
    assert!(first_error.contains("media file not found"));
    assert!(!widget.read_with(cx, |widget, _cx| widget.playback_loop_active));

    for _ in 0..3 {
        let keep_polling = cx.update(|cx| {
            widget.update(cx, |widget, cx| {
                widget.tick_playback(Duration::from_millis(33), cx)
            })
        });
        assert!(!keep_polling, "fatal playback remains terminal");
        assert_eq!(
            widget.read_with(cx, |widget, _cx| widget.error.clone()),
            Some(first_error.clone())
        );
    }
}

/// Build a `MediaBlockBody` carrying ontology + dispatchable provenance.
fn block_with_provenance(ontology: &str, tool: &str, prompt: &str) -> MediaBlockBody {
    MediaBlockBody {
        kind: "image".to_string(),
        src: "/tmp/img.png".to_string(),
        gallery_asset_id: None,
        ontology: Some(ontology.to_string()),
        provenance: BlockProvenance {
            tool: Some(tool.to_string()),
            server: Some(hkask_media::wire::MEDIA_SERVER.to_string()),
            args: serde_json::json!({ "prompt": prompt }),
            span_id: None,
        },
    }
}

/// Build a `MediaBlockBody` without provenance (the older block shape).
fn block_without_provenance() -> MediaBlockBody {
    MediaBlockBody {
        kind: "image".to_string(),
        src: "/tmp/img.png".to_string(),
        gallery_asset_id: None,
        ontology: None,
        provenance: BlockProvenance::default(),
    }
}

#[gpui::test]
async fn explain_dispatches_describe_image_for_creative_work(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    let mock = Arc::new(MockToolInvoker {
        calls: Mutex::new(Vec::new()),
        result: Mutex::new(Ok("a cat in space".to_string())),
    });
    hkask_tool_invoker::set_tool_invoker(Some(mock.clone()));

    let block = block_with_provenance(
        hkask_bridge_ontology::omc::CREATIVE_WORK,
        "image_create_collage",
        "a cat",
    );
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| widget.on_explain_click(cx));
    });
    cx.run_until_parked();

    let calls = mock.calls.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(calls.len(), 1, "exactly one explain dispatch");
    assert_eq!(calls[0].0, hkask_media::wire::MEDIA_SERVER);
    // The "I" pattern: omc:CreativeWork → describe_image.
    assert_eq!(calls[0].1, "describe_image");
    // Strict schema args: only `image_url`, never raw provenance keys.
    assert_eq!(
        calls[0].2,
        serde_json::json!({ "image_url": "/tmp/img.png" })
    );

    let (result, error) = cx.update(|cx| {
        widget.read_with(cx, |widget, _cx| {
            (widget.explain_result.clone(), widget.explain_error.clone())
        })
    });
    assert_eq!(result.as_deref(), Some("a cat in space"));
    assert!(error.is_none(), "no error on success");
}

#[gpui::test]
async fn explain_dispatches_gallery_analyze_for_scene(cx: &mut TestAppContext) {
    // The "I" pattern: omc:Scene → gallery_analyze (not describe_image).
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    let mock = Arc::new(MockToolInvoker {
        calls: Mutex::new(Vec::new()),
        result: Mutex::new(Ok("scene analysis".to_string())),
    });
    hkask_tool_invoker::set_tool_invoker(Some(mock.clone()));

    let block = block_with_provenance(
        hkask_bridge_ontology::omc::SCENE,
        "gallery_analyze",
        "scene",
    );
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| widget.on_explain_click(cx));
    });
    cx.run_until_parked();

    let calls = mock.calls.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, hkask_media::wire::MEDIA_SERVER);
    assert_eq!(
        calls[0].1, "gallery_analyze",
        "Scene dispatches gallery_analyze"
    );
    assert_eq!(calls[0].2, serde_json::json!({ "mode": "new" }));
}

#[gpui::test]
async fn explain_gallery_analyze_selection_validates_image_indices(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    for (raw_args, expected_args) in [
        (
            serde_json::json!({ "image_indices": [0, 2] }),
            serde_json::json!({ "mode": "selection", "image_indices": [0, 2] }),
        ),
        (
            serde_json::json!({ "image_indices": [] }),
            serde_json::json!({ "mode": "new" }),
        ),
        (
            serde_json::json!({ "image_indices": ["bad"] }),
            serde_json::json!({ "mode": "new" }),
        ),
    ] {
        let mock = Arc::new(MockToolInvoker {
            calls: Mutex::new(Vec::new()),
            result: Mutex::new(Ok("scene analysis".to_string())),
        });
        hkask_tool_invoker::set_tool_invoker(Some(mock.clone()));

        let mut block = block_with_provenance(
            hkask_bridge_ontology::omc::SCENE,
            "gallery_analyze",
            "scene",
        );
        block.provenance.args = raw_args;
        let reference = block.to_media_ref().expect("resolves");
        let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
        cx.update(|cx| {
            widget.update(cx, |widget, cx| widget.on_explain_click(cx));
        });
        cx.run_until_parked();

        let calls = mock.calls.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, hkask_media::wire::MEDIA_SERVER);
        assert_eq!(calls[0].1, "gallery_analyze");
        assert_eq!(calls[0].2, expected_args);
    }
}

#[gpui::test]
async fn gallery_recovery_reauthorizes_an_evicted_path_and_reloads(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    let gallery = tempfile::tempdir().expect("temp gallery");
    let path = gallery.path().join("evicted.png");
    let pixel: image::Rgba<u8> = image::Rgba([0, 0, 0, 255]);
    image::ImageBuffer::from_pixel(1, 1, pixel)
        .save(&path)
        .expect("write image fixture");

    let mock = Arc::new(MockToolInvoker {
        calls: Mutex::new(Vec::new()),
        result: Mutex::new(Ok(serde_json::json!({
            "image": { "path": path.to_string_lossy() }
        })
        .to_string())),
    });
    hkask_tool_invoker::set_tool_invoker(Some(mock.clone()));

    let mut block = block_with_provenance(
        hkask_bridge_ontology::omc::CREATIVE_WORK,
        "image_create_collage",
        "cat",
    );
    block.src = path.to_string_lossy().to_string();
    block.gallery_asset_id = Some("asset-evicted".to_string());
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));

    let (error, needs_recovery) = cx.update(|cx| {
        widget.read_with(cx, |widget, _cx| {
            (widget.error.clone(), widget.needs_gallery_reauthorization)
        })
    });
    assert!(error.is_some(), "the unapproved path fails to load");
    assert!(
        needs_recovery,
        "the failure is recoverable through the gallery"
    );

    cx.update(|cx| widget.update(cx, |widget, cx| widget.on_reopen_from_gallery(cx)));
    cx.run_until_parked();

    let calls = mock.calls.lock().unwrap_or_else(|e| e.into_inner()).clone();
    assert_eq!(calls.len(), 1, "one gallery re-authorization dispatch");
    assert_eq!(calls[0].0, hkask_media::wire::MEDIA_SERVER);
    assert_eq!(calls[0].1, "gallery_asset_detail");
    assert_eq!(
        calls[0].2,
        serde_json::json!({ "image_id": "asset-evicted" })
    );

    let (error, needs_recovery, recovery_error) = cx.update(|cx| {
        widget.read_with(cx, |widget, _cx| {
            (
                widget.error.clone(),
                widget.needs_gallery_reauthorization,
                widget.recovery_error.clone(),
            )
        })
    });
    assert!(
        error.is_none(),
        "the re-authorized path loads, got {error:?}"
    );
    assert!(!needs_recovery);
    assert!(recovery_error.is_none(), "got {recovery_error:?}");
}

#[gpui::test]
async fn gallery_recovery_without_an_asset_identity_is_honest(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    hkask_tool_invoker::set_tool_invoker(None);

    let block = block_without_provenance();
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.on_reopen_from_gallery(cx)));
    cx.run_until_parked();

    let recovery_error =
        cx.update(|cx| widget.read_with(cx, |widget, _cx| widget.recovery_error.clone()));
    assert!(
        recovery_error
            .as_deref()
            .is_some_and(|message| message.contains("no gallery identity")),
        "got {recovery_error:?}"
    );
}

#[test]
fn gallery_asset_path_uses_only_the_gallery_record() {
    let path = gallery_asset_path(
        &serde_json::json!({ "image": { "path": "/gallery/a.png" } }).to_string(),
    )
    .expect("path present");
    assert_eq!(path, PathBuf::from("/gallery/a.png"));

    let missing = gallery_asset_path(&serde_json::json!({ "tags": [] }).to_string())
        .expect_err("missing path is rejected");
    assert_eq!(missing, GalleryAssetPathError::MissingItem);
    assert_eq!(
        missing.to_string(),
        "The gallery no longer has this media item."
    );
}

#[test]
fn gallery_asset_path_rejects_malformed_object_data() {
    for text in ["not json", "[]", "null"] {
        let error = gallery_asset_path(text).expect_err("object data required");
        assert_eq!(error, GalleryAssetPathError::MalformedObject);
        assert_eq!(
            error.to_string(),
            "The gallery returned malformed object data."
        );
    }
}

#[gpui::test]
async fn explain_surfaces_error_when_no_invoker(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    hkask_tool_invoker::set_tool_invoker(None);

    let block = block_with_provenance(
        hkask_bridge_ontology::omc::CREATIVE_WORK,
        "image_create_collage",
        "a cat",
    );
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| widget.on_explain_click(cx));
    });
    cx.run_until_parked();

    let (error, result) = cx.update(|cx| {
        widget.read_with(cx, |widget, _cx| {
            (widget.explain_error.clone(), widget.explain_result.clone())
        })
    });
    assert_eq!(
        error.as_deref(),
        Some(hkask_tool_invoker::NOT_WIRED_MESSAGE)
    );
    assert!(result.is_none(), "no result without an invoker");
}

#[gpui::test]
async fn explain_surfaces_error_on_tool_failure(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _restore = InvokerGuard;
    let mock = Arc::new(MockToolInvoker {
        calls: Mutex::new(Vec::new()),
        result: Mutex::new(Err(hkask_tool_invoker::InvokeError::Failed {
            message: "describe_image unavailable".to_string(),
            kind: None,
        })),
    });
    hkask_tool_invoker::set_tool_invoker(Some(mock));

    let block = block_with_provenance(
        hkask_bridge_ontology::omc::CREATIVE_WORK,
        "image_create_collage",
        "a cat",
    );
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| widget.on_explain_click(cx));
    });
    cx.run_until_parked();

    let (error, result) = cx.update(|cx| {
        widget.read_with(cx, |widget, _cx| {
            (widget.explain_error.clone(), widget.explain_result.clone())
        })
    });
    assert_eq!(
        error.as_deref(),
        Some("describe_image unavailable"),
        "tool error surfaced visibly"
    );
    assert!(result.is_none(), "no result on failure");
}

#[gpui::test]
async fn affordances_not_rendered_without_provenance(cx: &mut TestAppContext) {
    // The additive contract: older blocks without provenance render only
    // the media + transport (no affordances).
    let block = block_without_provenance();
    let reference = block.to_media_ref().expect("resolves");
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new_with_block(reference, block, cx)));
    let affordances = cx.update(|cx| widget.update(cx, |widget, cx| widget.render_affordances(cx)));
    assert!(
        affordances.is_empty(),
        "no affordances rendered without dispatchable provenance"
    );
}

#[test]
fn truncate_explain_result_short_passthrough() {
    assert_eq!(truncate_explain_result("short"), "short");
}

#[test]
fn truncate_explain_result_long_truncates() {
    let long: String = "a".repeat(500);
    let truncated = truncate_explain_result(&long);
    assert!(truncated.ends_with('…'));
    assert!(truncated.chars().count() <= 281); // 280 + ellipsis
}

#[test]
fn explain_tool_for_omc_dispatches_correctly() {
    // The "I" pattern: ontology concept drives the explain tool.
    // Uses the shared `hkask_bridge_ontology::omc::explain_tool_for`.
    // Every OMC input is a fixture-verified bridge constant — the former
    // `omc:Version` / `omc:MediaSource` inputs were fabricated (OMC v2.8
    // publishes no such classes; versioning is VersionInfo, captured
    // source material is Capture).
    use hkask_bridge_ontology::omc::{
        ASSET, CAPTURE, CREATIVE_WORK, SCENE, SEQUENCE, SHOT, VERSION_INFO,
    };
    assert_eq!(explain_tool_for(SCENE), "gallery_analyze");
    assert_eq!(explain_tool_for(ASSET), "gallery_analyze");
    assert_eq!(explain_tool_for(CREATIVE_WORK), "describe_image");
    assert_eq!(explain_tool_for(VERSION_INFO), "describe_image");
    assert_eq!(explain_tool_for(CAPTURE), "describe_image");
    assert_eq!(explain_tool_for(SEQUENCE), "describe_image");
    assert_eq!(explain_tool_for(SHOT), "describe_image");
    // Non-OMC and unknown concepts fall back to the general explain tool.
    assert_eq!(
        explain_tool_for(hkask_bridge_ontology::sumo::CORPORATION),
        "describe_image"
    );
    assert_eq!(explain_tool_for(""), "describe_image");
}

/// dcterms:identifier: `MediaWidget::seek_to_secs`
/// expect: An absolute seek moves audio playback to the requested time.
/// [P1] Motivating: click-to-seek must land on the clicked word, not near it.
/// The load gate is the surfaced error state, not the eagerly-constructed
/// player: an empty player is present from widget construction, so a
/// fixture outside the approved roots "loads" vacuously while the
/// actual read fails — the 2026-10-25 false positive this test replaces.
/// Serializes this test against every other sink-opening test — the
/// four invoker tests, the five local-video tests, and the three
/// video_decoder device tests, all on the shared GLOBAL_TEST_LOCK
/// (parallel default-sink opens raced the audio playback's position
/// reads; the local-only flake never reached CI's serial executor).
/// The test harness runs each test on its own thread, so a waiter
/// blocks its thread while the holder finishes — no shared executor,
/// no deadlock.
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn seek_to_secs_positions_audio_playback(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = audio_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Audio,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.audio_loading
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.error.is_none()),
        "the approved-root fixture loads: {:?}",
        widget.read_with(cx, |widget, _cx| widget.error.clone())
    );
    let duration = widget.read_with(cx, |widget, _cx| {
        widget
            .audio_player
            .as_ref()
            .map_or(Duration::ZERO, |player| player.duration())
    });
    assert!(
        duration >= Duration::from_millis(2900) && duration <= Duration::from_millis(3100),
        "the decoder reports the 3s fixture duration (got {duration:?})"
    );
    assert_eq!(
        widget.read_with(cx, |widget, _| widget.transport_position_secs()),
        Some(0.0),
        "the pane's position source covers the loaded audio at zero"
    );
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    let play_deadline = std::time::Instant::now() + Duration::from_secs(3);
    while widget.read_with(cx, |widget, _cx| {
        widget.audio_player.as_ref().map_or(true, |player| {
            player.position() < Duration::from_millis(1200)
        })
    }) && std::time::Instant::now() < play_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert!(
        widget
            .read_with(cx, |widget, _cx| widget.audio_player.as_ref().is_some_and(
                |player| player.position() >= Duration::from_millis(1200)
            )),
        "natural playback advances past 1.2s before the seek"
    );
    cx.update(|cx| widget.update(cx, |widget, cx| widget.seek_to_secs(0.5, cx)));
    // A backward jump is impossible under natural playback — only a real
    // seek drops the position back below 800ms.
    let seek_deadline = std::time::Instant::now() + Duration::from_secs(1);
    while widget.read_with(cx, |widget, _cx| {
        widget.audio_player.as_ref().map_or(true, |player| {
            player.position() >= Duration::from_millis(800)
        })
    }) && std::time::Instant::now() < seek_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert!(
        widget
            .read_with(cx, |widget, _cx| widget.audio_player.as_ref().is_some_and(
                |player| player.position() < Duration::from_millis(800)
            )),
        "seek_to_secs(0.5) jumps audio playback backward to ~0.5s"
    );
    // The edit toolbar's marks cover audio too (2026-10-27): the same
    // transport position source drives both media kinds, so trim is
    // dispatchable on audio — mark in at the post-seek position while
    // playing, advance past it, mark out, and the toolbar reports a
    // dispatchable range.
    cx.update(|cx| widget.update(cx, |widget, cx| widget.mark_in(cx)));
    let mark_out_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while widget.read_with(cx, |widget, _| {
        !widget
            .mark_in_secs
            .zip(widget.transport_position_secs())
            .is_some_and(|(in_secs, position)| in_secs + 0.2 <= position)
    }) && std::time::Instant::now() < mark_out_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    cx.update(|cx| widget.update(cx, |widget, cx| widget.mark_out(cx)));
    let (_position_label, marks_label, trim_ready) =
        widget.read_with(cx, |widget, _| widget.edit_state_labels());
    assert!(
        trim_ready,
        "audio marks produce a dispatchable trim range: {marks_label}"
    );
    assert!(
        marks_label.starts_with("in "),
        "the toolbar reports both marks: {marks_label}"
    );
}

/// expect: At 2× speed the audio position advances at twice wall-clock —
/// 1.6s of media time arrives in strictly less wall time than 1×
/// playback needs (≥1.6s), and the media-time rate stays ≥1.5× wall.
/// [P1] Motivating: the transport's speed control must actually speed the
/// audio clock, not just the label (Reduct/Descript table-stakes parity).
/// pre: the approved-root 3s audio fixture loads without error, the
/// transport cycles 1× → 1.25× → 1.5× → 2×.
/// post: after playing at 2×, the position delta reaches ≥1600ms with wall
/// elapsed <1.2s and delta ≥ 1.5× wall. The bounds discriminate on a
/// real-time-cadenced output device (the gate environment); a CI null sink
/// that drains faster than real time satisfies them vacuously — the
/// discrimination claim is scoped to the real-device gates.
/// Serializes on GLOBAL_TEST_LOCK like every sink-opening test.
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn speed_two_x_advances_audio_position_at_double_wall_clock(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = audio_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Audio,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.audio_loading
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.error.is_none()),
        "the approved-root fixture loads: {:?}",
        widget.read_with(cx, |widget, _cx| widget.error.clone())
    );
    // Cycle 1× → 1.25× → 1.5× → 2× — the transport's only speed entry point.
    for _ in 0..3 {
        cx.update(|cx| {
            widget.update(cx, |widget, cx| {
                widget.handle_transport_event(&TransportEvent::CycleSpeed, cx)
            })
        });
    }
    assert_eq!(
        widget.read_with(cx, |widget, _cx| widget.last_transport.map(|s| s.speed)),
        Some(2.0),
        "three cycles from 1× land on 2× and the transport state reports it"
    );
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    let wall_start = std::time::Instant::now();
    let position_start = widget.read_with(cx, |widget, _cx| {
        widget
            .audio_player
            .as_ref()
            .map_or(Duration::ZERO, |p| p.position())
    });
    let play_deadline = wall_start + Duration::from_secs(3);
    while widget.read_with(cx, |widget, _cx| {
        widget.audio_player.as_ref().map_or(true, |p| {
            p.position().saturating_sub(position_start) < Duration::from_millis(1600)
        })
    }) && std::time::Instant::now() < play_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    let wall_elapsed = wall_start.elapsed();
    let delta = widget.read_with(cx, |widget, _cx| {
        widget
            .audio_player
            .as_ref()
            .map_or(Duration::ZERO, |p| p.position())
            .saturating_sub(position_start)
    });
    assert!(
        delta >= Duration::from_millis(1600),
        "2× playback advances the audio clock past 1.6s of media (got {delta:?})"
    );
    assert!(
        wall_elapsed < Duration::from_millis(1200),
        "2× playback reaches 1.6s of media in <1.2s wall (took {wall_elapsed:?}; 1× needs ≥1.6s)"
    );
    assert!(
        delta >= wall_elapsed.mul_f32(1.5),
        "media time advances at ≥1.5× wall clock (delta {delta:?} over {wall_elapsed:?})"
    );
}

/// expect: At 2× speed the VIDEO position advances at twice wall-clock —
/// the CycleSpeed command reaches the worker, the audio pipeline's output
/// player speeds, and the shared timeline rebases at the new rate.
/// [P1] Motivating: speed on both media kinds is the S4 objective; the
/// video chain (transport → command → worker → decoder pipeline) must
/// actually speed, not just the audio-kind path.
/// pre: the 2s video+audio opus fixture loads its first frame without
/// error; the transport cycles to 2×.
/// post: after playing at 2×, the position delta reaches ≥900ms of media
/// in <0.8s wall and at ≥1.5× wall (1× needs ≥0.9s; 2× ≈ 0.45s). The
/// bounds discriminate on a real-time-cadenced output device — a CI null
/// sink that drains faster than real time satisfies them vacuously.
/// Serializes on GLOBAL_TEST_LOCK like every sink-opening test.
#[cfg(feature = "video")]
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn speed_two_x_advances_video_position_at_double_wall_clock(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_with_audio_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.current_frame.is_none()
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.current_frame.is_some()),
        "the opus video fixture loads its first frame"
    );
    // Cycle 1× → 1.25× → 1.5× → 2× — the full widget → command → worker
    // → decoder pipeline chain.
    for _ in 0..3 {
        cx.update(|cx| {
            widget.update(cx, |widget, cx| {
                widget.handle_transport_event(&TransportEvent::CycleSpeed, cx)
            })
        });
    }
    assert_eq!(
        widget.read_with(cx, |widget, _cx| widget.last_transport.map(|s| s.speed)),
        Some(2.0),
        "three cycles from 1× land on 2× and the transport state reports it"
    );
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    let wall_start = std::time::Instant::now();
    let position_start = widget
        .read_with(cx, |widget, _cx| widget.transport_position_secs())
        .unwrap_or(0.0);
    let play_deadline = wall_start + Duration::from_secs(3);
    while widget.read_with(cx, |widget, _cx| {
        widget
            .transport_position_secs()
            .is_none_or(|position| position - position_start < 0.9)
    }) && std::time::Instant::now() < play_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    let wall_elapsed = wall_start.elapsed();
    let delta = Duration::from_secs_f64(
        widget
            .read_with(cx, |widget, _cx| widget.transport_position_secs())
            .unwrap_or(0.0)
            - position_start,
    );
    assert!(
        delta >= Duration::from_millis(900),
        "2× playback advances the video clock past 0.9s of media (got {delta:?})"
    );
    assert!(
        wall_elapsed < Duration::from_millis(800),
        "2× playback reaches 0.9s of video media in <0.8s wall (took {wall_elapsed:?}; 1× needs ≥0.9s)"
    );
    assert!(
        delta >= wall_elapsed.mul_f32(1.5),
        "video media time advances at ≥1.5× wall clock (delta {delta:?} over {wall_elapsed:?})"
    );
}

/// dcterms:identifier: `clamp_seek_target`
/// expect: Seek targets clamp to [0, duration] when known and stay
/// non-negative when unknown.
/// [P1] Motivating: a stray overshoot must never seek past the media end.
#[test]
fn clamp_seek_target_bounds_the_request() {
    let duration = Duration::from_secs(3);
    assert_eq!(clamp_seek_target(1.5, duration), 1.5);
    assert_eq!(clamp_seek_target(99.0, duration), 3.0);
    assert_eq!(clamp_seek_target(-4.0, duration), 0.0);
    assert_eq!(clamp_seek_target(7.0, Duration::ZERO), 7.0);
    assert_eq!(clamp_seek_target(-4.0, Duration::ZERO), 0.0);
}

/// dcterms:identifier: `MediaWidget::seek_to_secs`
/// expect: Non-finite targets (NaN, ±inf) are ignored — no panic, no
/// state change — on a widget with no media loaded (the eagerly-
/// constructed players). NaN poisons the clamp and ±inf panics
/// `Duration::from_secs_f64`; the guard is the public API's defense
/// (2026-10-26 review).
/// [P1] Motivating: a public seek API must never take down the
/// foreground thread on a bad input.
#[gpui::test]
async fn seek_to_secs_ignores_non_finite_targets(cx: &mut TestAppContext) {
    let widget = cx.new(|cx| {
        MediaWidget::new(
            MediaRef::new(
                "file:///nonexistent/non-finite-seek-probe.wav".into(),
                MediaKind::Audio,
            ),
            cx,
        )
    });
    cx.run_until_parked();
    widget.update(cx, |widget, cx| {
        widget.seek_to_secs(f64::NAN, cx);
        widget.seek_to_secs(f64::INFINITY, cx);
        widget.seek_to_secs(f64::NEG_INFINITY, cx);
        // No panic, and an untouched transport: nothing was loaded.
        assert_eq!(widget.transport_position_secs(), Some(0.0));
        assert!(!widget.is_transport_playing());
    });
}

/// dcterms:identifier: `MediaWidget::seek_to_secs`
/// expect: An absolute seek moves video playback to the requested frame.
/// [P1] Motivating: click-to-seek must land on the clicked word, not near it.
#[cfg(feature = "video")]
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn seek_to_secs_positions_loaded_video(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = video_fixture();
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = cx.update(|cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.current_frame.is_none()
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.current_frame.is_some()),
        "video fixture loads"
    );
    cx.update(|cx| widget.update(cx, |widget, cx| widget.seek_to_secs(0.5, cx)));
    let seek_deadline = std::time::Instant::now() + Duration::from_secs(2);
    while widget.read_with(cx, |widget, _cx| {
        widget
            .video_player
            .as_ref()
            .and_then(|player| player.delivery_stats().last_consumed_pts_ms)
            != Some(500)
    }) && std::time::Instant::now() < seek_deadline
    {
        let timer = cx.update(|cx| cx.background_executor().timer(Duration::from_millis(10)));
        timer.await;
        cx.run_until_parked();
    }
    assert_eq!(
        widget.read_with(cx, |widget, _cx| {
            widget
                .video_player
                .as_ref()
                .and_then(|player| player.delivery_stats().last_consumed_pts_ms)
        }),
        Some(500),
        "seek_to_secs(0.5) lands on the 500ms frame"
    );
}

/// expect: A foreground stall longer than VISIBILITY_GRACE does not suspend
/// a visible player. The same stall starves the render heartbeat, so a
/// delayed tick opens a bounded recheck window before suspension is allowed.
/// [P1] Motivating: A busy editor must not stop visible playback.
/// pre: a mounted, visibility-managed widget playing a video with audio.
/// post: after a 400ms foreground stall, playback is still active, the
/// widget is not suspended, and the media position has advanced past it.
#[cfg(feature = "video")]
#[allow(clippy::await_holding_lock)]
#[gpui::test]
async fn foreground_stall_does_not_suspend_visible_playback(cx: &mut TestAppContext) {
    let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    struct Host {
        widget: Entity<MediaWidget>,
    }
    impl gpui::Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.widget.clone())
        }
    }
    cx.update(|cx| {
        if !cx.has_global::<settings::SettingsStore>() {
            settings::init(cx);
        }
        if !cx.has_global::<theme::GlobalTheme>() {
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        }
    });
    let window = cx.add_empty_window();
    let window_handle = window.window_handle();
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("test_data/playback-30fps.mp4");
    let reference = MediaRef::new(
        SharedString::from(path.to_string_lossy().to_string()),
        MediaKind::Video,
    );
    let widget = window.update(|_window, cx| cx.new(|cx| MediaWidget::new(reference, cx)));
    window.update(|window, cx| {
        window.replace_root(cx, |_window, _cx| Host {
            widget: widget.clone(),
        });
    });
    cx.update(|cx| widget.update(cx, |widget, cx| widget.load(cx)));
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget.current_frame.is_none()
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.current_frame.is_some()),
        "fixture poster frame loads"
    );
    cx.update(|cx| widget.update(cx, |widget, cx| widget.mark_visible(cx)));
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.handle_transport_event(&TransportEvent::TogglePlay, cx)
        })
    });
    // Wait for the worker to reach active playback instead of sleeping for a
    // fixed warm-up window.
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        !(widget.playback_loop_active
            && widget
                .video_player
                .as_ref()
                .is_some_and(|player| player.position() > Duration::ZERO))
    })
    .await;
    assert!(
        widget.read_with(cx, |widget, _cx| widget.playback_loop_active),
        "playback loop starts before the stall"
    );

    // Model a delayed playback tick after the render heartbeat has gone
    // stale. The age and tick delta are set explicitly; no real 400ms
    // sleep is needed to cross VISIBILITY_GRACE.
    let stalled_at = Instant::now() - VISIBILITY_GRACE - Duration::from_millis(1);
    let (keep_going, suspended_during_stall) = cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            widget.last_visible_at = stalled_at;
            let keep_going = widget.tick_playback(VISIBILITY_GRACE + Duration::from_millis(1), cx);
            (keep_going, widget.suspended)
        })
    });
    assert!(keep_going, "the delayed tick opens a recheck window");
    assert!(!suspended_during_stall, "the recheck defers suspension");
    assert!(
        widget.read_with(cx, |widget, _cx| widget
            .visibility_recheck_deadline
            .is_some()),
        "the delayed tick must arm the bounded recheck"
    );

    // Deliver the production renderer's heartbeat inside the recheck
    // window, then run the next tick.
    cx.update_window(window_handle, |_, window, cx| {
        let arena_clear = window.draw(cx);
        arena_clear.clear(cx);
    })
    .unwrap();
    let heartbeat_age = widget.read_with(cx, |widget, _cx| widget.last_visible_at.elapsed());
    assert!(
        heartbeat_age <= VISIBILITY_GRACE,
        "the real draw must refresh the visibility heartbeat, age {heartbeat_age:?}"
    );
    cx.update(|cx| {
        widget.update(cx, |widget, cx| {
            assert!(
                widget.tick_playback(Duration::from_millis(8), cx),
                "the heartbeat lets playback continue"
            );
        });
    });

    let position_before_wait = widget.read_with(cx, |widget, _cx| {
        widget.video_player.as_ref().map(|player| player.position())
    });
    wait_until(cx, &widget, Duration::from_secs(2), |widget| {
        widget
            .video_player
            .as_ref()
            .map(|player| player.position())
            .is_none_or(|position| Some(position) <= position_before_wait)
    })
    .await;
    let (position, suspended, polling) = widget.read_with(cx, |widget, _cx| {
        (
            widget.video_player.as_ref().map(|player| player.position()),
            widget.suspended,
            widget.playback_loop_active,
        )
    });
    assert!(!suspended, "a busy UI must not read as offscreen");
    assert!(polling, "the playback loop must survive the stall");
    assert!(
        position > position_before_wait,
        "playback must advance after the stall, before {position_before_wait:?} after {position:?}"
    );
}
