use super::*;

#[tokio::test]
async fn keyframe_extraction_is_bounded_by_the_injected_deadline() {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().expect("temp dir");
    let script = directory.path().join("fake-ffmpeg");
    std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").expect("write fake ffmpeg");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake ffmpeg");
    let runner = FfmpegRunner::with_binary(
        script.to_string_lossy().into_owned(),
        directory.path().join("scratch"),
    );
    let error = runner
        .extract_keyframes_with_timeout("input.mp4", 2.0, 1, Duration::from_millis(200))
        .await
        .expect_err("a sleeping fake ffmpeg must hit the extraction deadline");
    assert!(
        matches!(error, crate::MediaError::FfmpegFailed(ref message)
            if message.contains("timed out after")),
        "unexpected error: {error:?}"
    );
}

#[tokio::test]
async fn ffmpeg_timeout_kills_a_stalled_child() {
    let mut command = Command::new("sleep");
    command.arg("30");
    let start = std::time::Instant::now();
    let error = FfmpegRunner::run_to_completion_with_timeout(
        command,
        "timeout test",
        Duration::from_millis(200),
    )
    .await
    .expect_err("a sleeping child must hit the wall-clock bound");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the timeout must fire promptly, not after the child exits"
    );
    assert!(
        matches!(error, crate::MediaError::FfmpegFailed(ref message)
            if message.contains("timed out after")),
        "unexpected error: {error:?}"
    );
}

/// The plan as comparable (mode, start, end) tuples.
fn clip_plan_modes(plan: &[ClipPlanSegment]) -> Vec<(&'static str, f64, f64)> {
    plan.iter()
        .map(|segment| {
            let mode = match segment.mode {
                ClipSegmentMode::StreamCopy => "copy",
                ClipSegmentMode::Reencode => "reencode",
            };
            (mode, segment.start_sec, segment.end_sec)
        })
        .collect()
}

/// The clip plan mirrors the S3 redaction plan's keyframe alignment:
/// every stream-copy span starts and ends on a keyframe, the
/// re-encode spans carry the frame-exact boundaries, and the plan
/// tiles the requested span exactly. Keyframes every 1s.
#[test]
fn clip_plan_tiles_keyframe_aligned_spans() {
    let keyframes = [0.0, 1.0, 2.0, 3.0];
    // Aligned both: one copy span, nothing to re-encode.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 1.0, 2.0)),
        vec![("copy", 1.0, 2.0)],
        "aligned bounds stream-copy whole"
    );
    // Unaligned start, aligned end: re-encode head, copy interior.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 0.2, 2.0)),
        vec![("reencode", 0.2, 1.0), ("copy", 1.0, 2.0)]
    );
    // Aligned start, unaligned end: copy interior, re-encode tail.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 1.0, 2.5)),
        vec![("copy", 1.0, 2.0), ("reencode", 2.0, 2.5)]
    );
    // Both unaligned with an interior: head, copy, tail.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 0.2, 3.8)),
        vec![
            ("reencode", 0.2, 1.0),
            ("copy", 1.0, 3.0),
            ("reencode", 3.0, 3.8)
        ]
    );
    // From zero: the copy starts at frame 0 — no degenerate head.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 0.0, 3.8)),
        vec![("copy", 0.0, 3.0), ("reencode", 3.0, 3.8)]
    );
}

/// No copyable interior → one whole-span re-encode (the S3 degradation
/// direction): inside one GOP, aligned with no whole GOP inside, no
/// keyframes at all, or a zero-length span.
#[test]
fn clip_plan_without_an_interior_reencodes_whole() {
    let keyframes = [0.0, 1.0, 2.0, 3.0];
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 2.1, 2.5)),
        vec![("reencode", 2.1, 2.5)],
        "inside one GOP"
    );
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 2.0, 2.5)),
        vec![("reencode", 2.0, 2.5)],
        "aligned at a keyframe but no whole GOP inside"
    );
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&[], 0.5, 2.0)),
        vec![("reencode", 0.5, 2.0)],
        "no keyframes enumerated"
    );
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 1.0, 1.0)),
        vec![("reencode", 1.0, 1.0)],
        "zero-length span is one degenerate re-encode"
    );
}

/// Boundary float slop within the keyframe-match tolerance is
/// aligned, not a phantom boundary segment — when the keyframe is at
/// or before the bound (the one-sided match). Slop the other way is
/// the BUG 2 case, pinned by
/// `clip_plan_keyframe_after_bound_is_not_aligned`.
#[test]
fn clip_plan_tolerates_boundary_float_slop() {
    let keyframes = [0.0, 1.0, 2.0];
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 1.0005, 2.0005)),
        vec![("copy", 1.0005, 2.0005)],
        "bounds with float slop past their keyframes copy whole"
    );
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 0.9999999999, 1.9999999999)),
        vec![("copy", 0.9999999999, 1.9999999999)],
        "sub-epsilon slop below a keyframe is still the keyframe"
    );
}

/// The BUG 2 classification pin (2026-10-30): within the old ±1ms
/// tolerance, a bound is aligned only on the one-sided side — keyframe
/// at or before the bound. A keyframe after the bound classifies
/// unaligned so the boundary re-encodes instead of a copy that would
/// land at the previous GOP's keyframe. RED under the symmetric
/// `|keyframe - bound| < 1ms` check this replaces.
#[test]
fn clip_plan_keyframe_after_bound_is_not_aligned() {
    let keyframes = [0.0, 1.0, 2.0];
    // Start bound 0.6ms below keyframe 1.0: the copy span starts at
    // the keyframe, never at the raw bound.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 0.9994, 2.5)),
        vec![("copy", 1.0, 2.0), ("reencode", 2.0, 2.5)],
        "a start bound below a keyframe is unaligned; the copy starts at the keyframe"
    );
    // End bound 0.6ms below keyframe 2.0: the copy cannot stop short
    // of a keyframe — the span re-encodes whole.
    assert_eq!(
        clip_plan_modes(&plan_clip_segments(&keyframes, 1.0, 1.9994)),
        vec![("reencode", 1.0, 1.9994)],
        "an end bound below a keyframe is unaligned; no copy span ends there"
    );
}

fn probe_with_codec(codec: &str) -> VideoProbeInfo {
    VideoProbeInfo {
        duration_secs: 10.0,
        video_duration_secs: Some(10.0),
        video_time_base: Some("1/90000".into()),
        audio_time_base: Some("1/48000".into()),
        width: 64,
        height: 48,
        codec: codec.to_string(),
        audio_codec: "aac".to_string(),
        fps: 30.0,
        bit_rate: 1_000,
        has_video_stream: true,
        has_audio_stream: true,
    }
}

/// The planned route requires the boundary encoder to match the codec
/// the stream-copied segments carry. HEVC/VP9/AV1 have no mapped
/// in-family encoder here, so they must degrade to the standalone
/// seek re-encode rather than concatenate HEVC copies with H.264
/// boundaries.
#[test]
fn clip_route_requires_copy_and_boundary_codecs_to_match() {
    let keyframes = vec![0.0, 1.0, 2.0, 3.0];
    for codec in ["h264", "mpeg4"] {
        assert!(
            matches!(
                clip_route_for_probe(&probe_with_codec(codec), keyframes.clone(), 0.2, 2.5),
                ClipRoute::Planned { .. }
            ),
            "{codec} should keep the planned route"
        );
    }
    for codec in ["hevc", "vp9", "av1"] {
        assert!(
            matches!(
                clip_route_for_probe(&probe_with_codec(codec), keyframes.clone(), 0.2, 2.5),
                ClipRoute::SeekReencode { .. }
            ),
            "{codec} must degrade to the seek re-encode"
        );
    }
}

/// An HEVC source clipped through the seek re-encode produces one
/// H.264 stream that decodes cleanly — the mixed-codec concat the
/// planned route would have produced is never built.
#[tokio::test]
#[allow(clippy::disallowed_methods)] // local ffmpeg probe; the test skips when libx265 is absent.
async fn hevc_clip_uses_seek_reencode_and_decodes() -> Result<(), Box<dyn std::error::Error>> {
    let encoders = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()?;
    if !String::from_utf8_lossy(&encoders.stdout).contains("libx265") {
        // Fixture encoder unavailable: the route unit test still pins
        // the decision; skip the decode check.
        return Ok(());
    }
    let root = tempfile::tempdir()?;
    let source = root.path().join("source-hevc.mp4");
    let encoded = tokio::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=64x48:rate=10",
            "-c:v",
            "libx265",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "keyint=10",
        ])
        .arg(&source)
        .output()
        .await?;
    if !encoded.status.success() {
        // The encoder is listed but cannot produce a fixture here.
        return Ok(());
    }
    let runner = FfmpegRunner::detect();
    assert!(runner.available, "ffmpeg is required for the HEVC check");
    let output = runner
        .clip(source.to_string_lossy().as_ref(), 0.2, 1.5)
        .await?;
    let probe = runner.probe(output.to_string_lossy().as_ref()).await?;
    assert_eq!(probe.codec, "h264", "the seek re-encode is standalone");
    let decoded = tokio::process::Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&output)
        .args(["-f", "null", "-"])
        .output()
        .await?;
    assert!(
        decoded.status.success(),
        "HEVC clip must decode cleanly: {}",
        String::from_utf8_lossy(&decoded.stderr)
    );
    Ok(())
}

#[test]
fn selected_pts_are_observed_not_ordinal_times_interval() {
    let stderr = "unrelated pts_time:99\n[Parsed_showinfo_1] n: 0 pts_time:3.7 pos:0\n[Parsed_showinfo_1] n: 1 pts_time:7.25 pos:10";
    assert_eq!(
        selected_frame_timestamps(stderr).expect("valid PTS"),
        vec![3.7, 7.25]
    );
    assert!(selected_frame_timestamps("[Parsed_showinfo_1] pts_time:NOPTS").is_err());
    assert!(selected_frame_timestamps("[Parsed_showinfo_1] pts_time:NaN").is_err());
    assert!(
        selected_frame_timestamps("[Parsed_showinfo_1] pts_time:2\n[Parsed_showinfo_1] pts_time:1")
            .is_err()
    );
}

#[tokio::test]
async fn concat_rejects_newline_injection_in_video_paths() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let runner = FfmpegRunner::with_binary("/bin/true".into(), scratch.path().to_path_buf());
    let injected = vec![
        "/tmp/a.mp4\nfile 'http://127.0.0.1:9000/internal.mp4'\n#.mp4".to_string(),
        "/tmp/b.mp4".to_string(),
    ];
    let err = runner
        .concat(&injected)
        .await
        .expect_err("newline in ffconcat path must be rejected");
    assert!(
        err.to_string().to_ascii_lowercase().contains("newline")
            || err.to_string().to_ascii_lowercase().contains("control"),
        "unexpected error: {err}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn extraction_refuses_unobserved_pts_and_cleans_scratch()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let (runner, output_dir) = fake_ffmpeg_runner(
        &root,
        "missing-pts.sh",
        "#!/bin/sh\nfor arg do pattern=$arg; done\noutput=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/001/')\nprintf frame > \"$output\"\n",
    )?;
    let error = runner
        .extract_keyframes("source.mp4", 2.0, 1)
        .await
        .expect_err("missing PTS must not be invented");
    assert!(error.to_string().contains("Missing source PTS"));
    assert_eq!(std::fs::read_dir(output_dir)?.count(), 0);
    Ok(())
}

#[cfg(unix)]
fn fake_ffmpeg_runner(
    root: &tempfile::TempDir,
    script_name: &str,
    script_body: &str,
) -> Result<(FfmpegRunner, PathBuf), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;

    let fake_ffmpeg = root.path().join(script_name);
    std::fs::write(&fake_ffmpeg, script_body)?;
    let mut permissions = std::fs::metadata(&fake_ffmpeg)?.permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&fake_ffmpeg, permissions)?;
    let output_dir = root.path().join("outputs");
    let runner = FfmpegRunner::with_binary(
        fake_ffmpeg.to_string_lossy().into_owned(),
        output_dir.clone(),
    );
    Ok((runner, output_dir))
}

#[tokio::test]
async fn clip_duration_check_rejects_short_video_under_correct_container_duration()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let output = directory.path().join("short-video.mp4");
    let runner = FfmpegRunner::detect();
    let mut command = runner.ffmpeg_cmd();
    command
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=64x64:rate=30:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
        ])
        .arg(&output);
    FfmpegRunner::run_to_completion(command, "short-video test fixture").await?;
    let probe = runner.probe(&output.to_string_lossy()).await?;
    assert_eq!(probe.duration_secs, 2.0);
    let error = runner
        .check_video_clip_duration(&output, 2.0, 30.0)
        .await
        .expect_err("matching container duration cannot hide a truncated video track");
    assert!(
        error.to_string().contains("video duration Some(1.0)"),
        "{error}"
    );
    Ok(())
}

/// expect: A missing local source keeps ffprobe's filesystem cause. [P1]
#[tokio::test]
async fn probe_missing_source_preserves_filesystem_cause() {
    let runner = FfmpegRunner::detect();
    assert!(runner.available, "ffprobe behavior requires ffmpeg on PATH");
    let missing = std::env::temp_dir().join("hkask-missing-video-probe.mp4");
    let error = runner
        .probe(&missing.to_string_lossy())
        .await
        .expect_err("missing source must fail");
    let message = error.to_string();
    assert!(message.contains(&missing.to_string_lossy().to_string()));
    assert!(message.contains("No such file or directory"), "{message}");
}

/// The probe fails closed when the container duration is absent,
/// non-string, or unparseable — never a fabricated 0.0 (card
/// a3b79378: the poison value anchored layer validation and every
/// pass's planning horizon).
#[test]
fn container_duration_fails_closed_instead_of_fabricating_zero() {
    let absent = serde_json::json!({});
    assert!(matches!(
        FfmpegRunner::parse_container_duration("x.ts", absent.get("format")),
        Err(crate::MediaError::DurationUnavailable { .. })
    ));
    let not_a_string = serde_json::json!({"format": {"duration": 12.5}});
    assert!(matches!(
        FfmpegRunner::parse_container_duration("x.ts", not_a_string.get("format")),
        Err(crate::MediaError::DurationUnavailable { .. })
    ));
    let na = serde_json::json!({"format": {"duration": "N/A"}});
    assert!(matches!(
        FfmpegRunner::parse_container_duration("capture.ts", na.get("format")),
        Err(crate::MediaError::DurationUnavailable { .. })
    ));
    let garbage = serde_json::json!({"format": {"duration": "later"}});
    assert!(matches!(
        FfmpegRunner::parse_container_duration("x.ts", garbage.get("format")),
        Err(crate::MediaError::DurationUnavailable { .. })
    ));
}

#[test]
fn container_duration_parses_numeric_seconds() {
    let probed = serde_json::json!({"format": {"duration": "12.5"}});
    assert_eq!(
        FfmpegRunner::parse_container_duration("x.mp4", probed.get("format")).unwrap(),
        12.5
    );
}

/// The render path's ffmpeg primitives must run real ffmpeg to
/// completion. Pins the SIGPIPE regression: tokio's `status()`
/// dropped the piped stderr read end, so the child died on its
/// banner write before producing any output ("exit code: None",
/// empty temp dir) — every live video render failed while the
/// suite stayed green because no test ran real ffmpeg.
#[tokio::test]
async fn clip_runs_real_ffmpeg_to_completion() {
    let runner = FfmpegRunner::detect();
    if !runner.available {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    runner.ensure_temp_dir().expect("temp dir");
    let source = runner.output_path("mp4");
    let mut generate = Command::new(&runner.ffmpeg_path);
    generate
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=1:size=128x96:rate=10")
        .arg("-c:v")
        .arg("mpeg4")
        .arg("-y")
        .arg(&source);
    let generated = generate.output().await.expect("generate test source");
    assert!(
        generated.status.success(),
        "test source generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let clipped = runner
        .clip(source.to_str().expect("utf-8 temp path"), 0.2, 0.8)
        .await
        .expect("clip must run ffmpeg to completion");
    let size = clipped.metadata().map(|m| m.len()).unwrap_or(0);
    assert!(size > 0, "clipped output is empty");
}

/// The clip exactness pin (2026-10-30): a non-keyframe-aligned clip must
/// carry exactly [start, end] — not the stream-copy B-frame bleed (the
/// copy starts at the keyframe at-or-before start; the `-to` boundary
/// lands reorder depth late). RED on the copy path (pinned live
/// 2026-10-29); GREEN on the whole-span re-encode — this fixture's only
/// keyframe is frame 0, so the plan has no copyable interior.
#[tokio::test]
async fn clip_of_unaligned_bounds_is_exact_not_bled() {
    let runner = FfmpegRunner::detect();
    if !runner.available {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    runner.ensure_temp_dir().expect("temp dir");
    let source = runner.output_path("mp4");
    let mut generate = Command::new(&runner.ffmpeg_path);
    generate
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=2:size=128x96:rate=10")
        .arg("-g")
        .arg("30")
        .arg("-c:v")
        .arg("mpeg4")
        .arg("-y")
        .arg(&source);
    let generated = generate.output().await.expect("generate gop-30 source");
    assert!(
        generated.status.success(),
        "gop-30 source generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let clipped = runner
        .clip(source.to_str().expect("utf-8 temp path"), 0.4, 0.9)
        .await
        .expect("clip must run ffmpeg to completion");
    let probed = runner
        .probe(clipped.to_str().expect("utf-8 temp path"))
        .await
        .expect("probe the clipped output");
    assert!(
        (probed.duration_secs - 0.5).abs() < 0.05,
        "clip of [0.4, 0.9] must carry exactly 0.5s, carried {}s — the \
         stream-copy B-frame bleed",
        probed.duration_secs
    );
}

/// The aligned-bounds pin (2026-10-30): even keyframe-aligned clip
/// bounds must not take a `-ss`/`-to` stream-copy path on a B-frame
/// source — its `-to` boundary lands reorder depth late (empirically
/// 12 frames for [1.0, 2.0] on this fixture, pinned live 2026-10-29;
/// ffmpeg 8.0.1). The exact copy comes from the segment muxer: exactly
/// the requested window, bit-stable.
#[tokio::test]
async fn clip_aligned_bounds_on_b_frames_is_exact() {
    let runner = FfmpegRunner::detect();
    if !runner.available {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    runner.ensure_temp_dir().expect("temp dir");
    let source = runner.output_path("mp4");
    let mut generate = Command::new(&runner.ffmpeg_path);
    generate
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc2=s=64x48:d=4:r=10")
        .arg("-g")
        .arg("10")
        .arg("-c:v")
        .arg("libx264")
        .arg("-y")
        .arg(&source);
    let generated = generate
        .output()
        .await
        .expect("generate h264 b-frame source");
    assert!(
        generated.status.success(),
        "h264 b-frame source generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let clipped = runner
        .clip(source.to_str().expect("utf-8 temp path"), 1.0, 2.0)
        .await
        .expect("clip must run ffmpeg to completion");
    let probed = runner
        .probe(clipped.to_str().expect("utf-8 temp path"))
        .await
        .expect("probe the clipped output");
    assert!(
        (probed.duration_secs - 1.0).abs() < 0.05,
        "clip of [1.0, 2.0] must carry exactly 1.0s, carried {}s — the \
         stream-copy B-frame overshoot",
        probed.duration_secs
    );
}

/// The BUG 2 exactness pin (2026-10-30): a clip bound just BELOW a
/// keyframe is unaligned and re-encodes — the symmetric ±1ms
/// tolerance classified it aligned and let the copy seek the
/// previous GOP's keyframe, widening the clip (reproduced live: a
/// bound 0.6ms below a keyframe on a 1s-GOP source). The window
/// [0.9994, 1.0332) holds exactly the frame at 1.0s.
#[tokio::test]
async fn clip_bound_below_a_keyframe_is_exact_not_gop_widened() {
    let runner = FfmpegRunner::detect();
    if !runner.available {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    runner.ensure_temp_dir().expect("temp dir");
    let source = runner.output_path("mp4");
    let mut generate = Command::new(&runner.ffmpeg_path);
    generate
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=2.1:size=128x96:rate=30")
        .arg("-g")
        .arg("30")
        .arg("-c:v")
        .arg("mpeg4")
        .arg("-y")
        .arg(&source);
    let generated = generate.output().await.expect("generate gop-1s source");
    assert!(
        generated.status.success(),
        "gop-1s source generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let clipped = runner
        .clip(source.to_str().expect("utf-8 temp path"), 0.9994, 1.0332)
        .await
        .expect("clip must run ffmpeg to completion");
    let probed = runner
        .probe(clipped.to_str().expect("utf-8 temp path"))
        .await
        .expect("probe the clipped output");
    assert!(
        probed.duration_secs > 0.01 && probed.duration_secs < 0.1,
        "clip of [0.9994, 1.0332] must carry exactly the frame at 1.0s \
         (~0.033s), carried {}s — the GOP-widened ±1ms alignment",
        probed.duration_secs
    );
}

/// The reel render concatenates stream-copied clips — the second
/// primitive of the render path, same regression class as clip.
#[tokio::test]
async fn concat_runs_real_ffmpeg_to_completion() {
    let runner = FfmpegRunner::detect();
    if !runner.available {
        eprintln!("skipping: ffmpeg not installed");
        return;
    }
    runner.ensure_temp_dir().expect("temp dir");
    let sources: Vec<PathBuf> = (0..2).map(|_| runner.output_path("mp4")).collect();
    for target in &sources {
        let mut generate = Command::new(&runner.ffmpeg_path);
        generate
            .arg("-f")
            .arg("lavfi")
            .arg("-i")
            .arg("testsrc=duration=1:size=128x96:rate=10")
            .arg("-c:v")
            .arg("mpeg4")
            .arg("-y")
            .arg(target);
        let generated = generate.output().await.expect("generate test source");
        assert!(
            generated.status.success(),
            "test source generation failed: {}",
            String::from_utf8_lossy(&generated.stderr)
        );
    }
    let paths: Vec<String> = sources
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    let concatenated = runner
        .concat(&paths)
        .await
        .expect("concat must run ffmpeg to completion");
    let size = concatenated.metadata().map(|m| m.len()).unwrap_or(0);
    assert!(size > 0, "concatenated output is empty");
}

/// expect: Keyframe filenames produced from FFmpeg's `%03d` pattern are discovered, and the
/// entire scratch batch is removed when its owner is dropped.
#[cfg(unix)]
#[tokio::test]
async fn extracted_keyframes_match_pattern_and_are_cleanup_owned()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let (runner, output_dir) = fake_ffmpeg_runner(
        &root,
        "extract-one.sh",
        "#!/bin/sh\nfor arg do pattern=$arg; done\noutput=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/001/')\nprintf frame > \"$output\"\nprintf '[Parsed_showinfo_1] n: 0 pts: 37 pts_time:3.7\\n' >&2\n",
    )?;

    let frames = runner.extract_keyframes("input.mp4", 2.0, 1).await?;
    assert_eq!(frames.len(), 1);
    assert_eq!(frames.timestamps_sec, vec![3.7]);
    assert_eq!(
        (&frames)
            .into_iter()
            .next()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str()),
        Some("frame_001.jpg")
    );
    drop(frames);
    assert_eq!(std::fs::read_dir(&output_dir)?.count(), 0);
    Ok(())
}

/// expect: A failed keyframe subprocess removes every scratch frame while preserving the
/// original FFmpeg cause.
#[cfg(unix)]
#[tokio::test]
async fn failed_keyframe_extraction_removes_partial_scratch_batch()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let (runner, output_dir) = fake_ffmpeg_runner(
        &root,
        "extract-then-fail.sh",
        "#!/bin/sh\nfor arg do pattern=$arg; done\noutput=$(printf '%s\\n' \"$pattern\" | sed 's/%03d/001/')\nprintf partial > \"$output\"\nprintf 'keyframe sentinel failure' >&2\nexit 23\n",
    )?;

    let error = runner
        .extract_keyframes("input.mp4", 2.0, 1)
        .await
        .expect_err("injected keyframe failure must surface");
    assert!(error.to_string().contains("keyframe sentinel failure"));
    assert_eq!(std::fs::read_dir(&output_dir)?.count(), 0);
    Ok(())
}

/// expect: ffmpeg is stopped when the call that started it is abandoned.
/// [P1] Measured on the installed server (round l2): a `video_clip` job
/// was cancelled, `job_status` answered `cancelled`, and its ffmpeg was
/// still encoding three seconds later and after the server had exited.
#[cfg(unix)]
#[tokio::test]
async fn an_abandoned_ffmpeg_run_is_stopped() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let pid_file = root.path().join("pid");
    let (runner, _output_dir) = fake_ffmpeg_runner(
        &root,
        "sleeper.sh",
        &format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep 30\n",
            pid_file.display()
        ),
    )?;
    let abandoned = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        runner.to_gif("input.mp4", 0.0, 1.0, 320, 10),
    )
    .await;
    assert!(abandoned.is_err(), "the stand-in ffmpeg outlasts the wait");
    let pid = std::fs::read_to_string(&pid_file)?.trim().to_string();
    for _ in 0..50 {
        // Gone, or a zombie waiting to be reaped (state Z): not running.
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| {
                stat.rsplit(')')
                    .next()
                    .map(|rest| rest.trim().chars().next())
            });
        if matches!(state, None | Some(Some('Z'))) {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("process {pid} is still running five seconds after its call was dropped");
}

/// expect: an ffmpeg failure is reported by its cause, without the
/// two-to-three-kilobyte startup banner in front of it.
#[test]
fn a_failure_message_omits_the_startup_banner() {
    let stderr = b"ffmpeg version 8.0.1 Copyright (c) 2000-2025 the FFmpeg developers\n  built with gcc 15\n  configuration: --prefix=/usr --enable-gpl\n  libavutil      60.  8.100 / 60.  8.100\n  libavcodec     62. 11.100 / 62. 11.100\nInvalid duration for option t: inf\nError opening input files: Invalid argument\n";
    assert_eq!(
        failure_text(stderr),
        "Invalid duration for option t: inf\nError opening input files: Invalid argument"
    );
}

/// expect: a filter option value survives both levels of ffmpeg's
/// filter-graph parsing.
#[test]
fn a_filter_option_value_is_escaped_at_both_levels() {
    assert_eq!(filter_option_value("/tmp/a b.txt"), "/tmp/a b.txt");
    assert_eq!(filter_option_value("a:b"), "a\\\\:b");
    assert_eq!(filter_option_value("it's"), "it\\\\\\'s");
    assert_eq!(filter_option_value("a,b;[c]"), "a\\,b\\;\\[c\\]");
}

/// expect: A failed FFmpeg process cannot leave a partial output or concat-list file behind.
/// pre: the subprocess writes its output path, then exits non-zero.
/// post: every local-video primitive returns its causal failure and its owned temp directory is empty.
#[cfg(unix)]
#[tokio::test]
async fn failed_ffmpeg_rolls_back_partial_outputs_and_lists()
-> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let (runner, output_dir) = fake_ffmpeg_runner(
        &root,
        "partial-then-fail.sh",
        "#!/bin/sh\nfor arg do output=$arg; done\nprintf partial > \"$output\"\nprintf 'injected partial-output failure' >&2\nexit 23\n",
    )?;

    let assert_rolled_back = |error: crate::MediaError| -> Result<(), Box<dyn std::error::Error>> {
        assert!(
            error
                .to_string()
                .contains("injected partial-output failure"),
            "FFmpeg stderr cause was lost: {error}"
        );
        assert_eq!(
            std::fs::read_dir(&output_dir)?.count(),
            0,
            "failed FFmpeg operation left rollback-owned files"
        );
        Ok(())
    };

    assert_rolled_back(
        runner
            .clip("input.mp4", 0.0, 1.0)
            .await
            .expect_err("clip must surface injected failure"),
    )?;
    assert_rolled_back(
        runner
            .to_gif("input.mp4", 0.0, 1.0, 320, 10)
            .await
            .expect_err("GIF conversion must surface injected failure"),
    )?;
    assert_rolled_back(
        runner
            .add_caption("input.mp4", "caption", "bottom", 24)
            .await
            .expect_err("caption must surface injected failure"),
    )?;
    // A valid input reaches the injected mux failure rather than the probe gate.
    let source = root.path().join("concat-input.mp4");
    crate::test_support::media_fixture(&source, &[]).await?;
    let source = source.to_string_lossy().into_owned();
    assert_rolled_back(
        runner
            .concat(&[source.clone(), source])
            .await
            .expect_err("concat must surface injected failure"),
    )?;
    assert_rolled_back(
        runner
            .capture_audio(1.0)
            .await
            .expect_err("audio capture must surface injected failure"),
    )?;
    assert_rolled_back(
        runner
            .audio_trim("input.wav", 0.0, 1.0)
            .await
            .expect_err("audio trim must surface injected failure"),
    )?;
    assert_rolled_back(
        runner
            .audio_concat(&["first.wav".to_string(), "second.wav".to_string()])
            .await
            .expect_err("audio concat must surface injected failure"),
    )?;
    Ok(())
}

/// Read (video start, audio start, video duration, audio duration) from
/// the container. Used to test the EDL render's A/V timing, not just its
/// file existence.
async fn stream_timing(_ffmpeg: &FfmpegRunner, path: &std::path::Path) -> (f64, f64, f64, f64) {
    let mut command = FfmpegRunner::ffprobe_cmd();
    command
        .arg("-v")
        .arg("error")
        .arg("-show_entries")
        .arg("stream=codec_type,start_time,duration")
        .arg("-of")
        .arg("json")
        .arg("-i")
        .arg(path);
    let output = FfmpegRunner::run_ffprobe_bounded(command, "sync test")
        .await
        .expect("ffprobe runs");
    assert!(
        output.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("JSON");
    let mut timing = (0.0, 0.0, 0.0, 0.0);
    for stream in value["streams"].as_array().into_iter().flatten() {
        let start = stream["start_time"]
            .as_str()
            .and_then(|raw| raw.parse::<f64>().ok())
            .unwrap_or(0.0);
        let duration = stream["duration"]
            .as_str()
            .and_then(|raw| raw.parse::<f64>().ok())
            .unwrap_or(0.0);
        match stream["codec_type"].as_str() {
            Some("video") => {
                timing.0 = start;
                timing.2 = duration;
            }
            Some("audio") => {
                timing.1 = start;
                timing.3 = duration;
            }
            _ => {}
        }
    }
    timing
}

/// Measure flash/blip marker times in a rendered fixture. Video markers
/// are full-frame white flashes (YAVG > 200); audio markers are 1 kHz
/// blips above -30 dB RMS, after EBU R37's concurrent flash/blip method.
async fn marker_times(
    ffmpeg: &FfmpegRunner,
    path: &std::path::Path,
    stream: &str,
    filter: &str,
    key: &str,
    threshold: f64,
) -> Vec<f64> {
    let mut command = ffmpeg.ffmpeg_cmd();
    command.arg("-i").arg(path).arg("-map").arg(stream);
    if stream.starts_with("0:v") {
        command.arg("-vf").arg(filter);
    } else {
        command.arg("-af").arg(filter);
    }
    let output = command
        .arg("-f")
        .arg("null")
        .arg("-")
        .output()
        .await
        .expect("marker probe runs");
    assert!(
        output.status.success(),
        "marker probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stderr);
    let mut current_time = None;
    let mut times = Vec::new();
    for line in text.lines() {
        if let Some(at) = line.find("pts_time:") {
            current_time = line[at + "pts_time:".len()..]
                .split_whitespace()
                .next()
                .and_then(|raw| raw.parse::<f64>().ok());
        }
        if let Some(at) = line.find(key) {
            let value = line[at + key.len()..].trim().parse::<f64>();
            if let (Ok(value), Some(time)) = (value, current_time)
                && value > threshold
            {
                times.push(time);
            }
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).expect("finite marker times"));
    let mut deduped: Vec<f64> = Vec::new();
    for time in times {
        if deduped
            .last()
            .is_none_or(|last| (time - *last).abs() > 0.05)
        {
            deduped.push(time);
        }
    }
    deduped
}

/// Regression: an EDL time plan must not introduce a container-level
/// audio/video start or duration split. Before the single-pass path, the
/// clip-then-stream-copy route measured 23 ms on this fixture and 21 ms
/// on a real H.264/AAC source; this test guards the replacement.
#[tokio::test]
async fn edl_time_plan_keeps_av_streams_aligned() {
    let ffmpeg = FfmpegRunner::detect();
    if !ffmpeg.available {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let source = dir.path().join("sync-source.mp4");
    let made = Command::new("ffmpeg")
        .arg("-y")
        .arg("-v")
        .arg("error")
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=2:size=64x48:rate=30")
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg(
            "aevalsrc=if(between(t\\,0.5\\,0.533333)+between(t\\,1.5\\,1.533333)\\,sin(2*PI*1000*t)\\,0):sample_rate=48000:duration=2",
        )
        .arg("-vf")
        .arg(
            "drawbox=x=0:y=0:w=iw:h=ih:color=white:t=fill:enable='between(t\\,0.5\\,0.533333)+between(t\\,1.5\\,1.533333)'",
        )
        .arg("-c:v")
        .arg("libx264")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg("-c:a")
        .arg("aac")
        .arg("-shortest")
        .arg(&source)
        .output()
        .await
        .expect("ffmpeg fixture runs");
    assert!(
        made.status.success(),
        "fixture failed: {}",
        String::from_utf8_lossy(&made.stderr)
    );
    let source = source.to_string_lossy().into_owned();
    let (output, _format, _intermediates) = crate::assets::render_time_plan(
        &ffmpeg,
        &source,
        &[(0.2, 0.8), (1.2, 1.8)],
        false,
        "sync test",
    )
    .await
    .expect("time plan renders");
    let (video_start, audio_start, video_duration, audio_duration) =
        stream_timing(&ffmpeg, &output).await;
    assert!(
        (video_start - audio_start).abs() <= 0.01,
        "stream starts differ: video {video_start:.6}, audio {audio_start:.6}"
    );
    assert!(
        (video_duration - audio_duration).abs() <= 0.03,
        "stream durations differ: video {video_duration:.6}, audio {audio_duration:.6}"
    );

    let flashes = marker_times(
        &ffmpeg,
        &output,
        "0:v:0",
        "signalstats,metadata=mode=print:key=lavfi.signalstats.YAVG",
        "lavfi.signalstats.YAVG=",
        200.0,
    )
    .await;
    let blips = marker_times(
        &ffmpeg,
        &output,
        "0:a:0",
        "asetnsamples=n=480:p=0,astats=metadata=1:reset=1,ametadata=mode=print:key=lavfi.astats.Overall.RMS_level",
        "lavfi.astats.Overall.RMS_level=",
        -30.0,
    )
    .await;
    assert_eq!(flashes.len(), 2, "flash markers missing: {flashes:?}");
    assert_eq!(blips.len(), 2, "blip markers missing: {blips:?}");
    for (flash, blip) in flashes.iter().zip(&blips) {
        assert!(
            (flash - blip).abs() <= 0.02,
            "flash {flash:.3}s and blip {blip:.3}s exceed the 20 ms test tolerance"
        );
    }
    assert!(
        (flashes[0] - 0.3).abs() <= 0.04 && (flashes[1] - 0.9).abs() <= 0.04,
        "markers moved off their expected timeline: {flashes:?}"
    );
}

#[tokio::test]
async fn time_plan_refuses_an_unbounded_filter_graph() {
    let ffmpeg = FfmpegRunner::detect();
    if !ffmpeg.available {
        return;
    }
    let plan: Vec<(f64, f64)> = (0..=MAX_TIME_PLAN_RANGES)
        .map(|index| {
            let start = index as f64 * 0.1;
            (start, start + 0.05)
        })
        .collect();
    let error = ffmpeg
        .render_time_plan_single_pass("unused", &plan, &probe_with_codec("h264"))
        .await
        .expect_err("oversized plan must be refused before ffmpeg runs");
    assert!(
        error.to_string().contains("the maximum is 256"),
        "unexpected error: {error}"
    );
}
