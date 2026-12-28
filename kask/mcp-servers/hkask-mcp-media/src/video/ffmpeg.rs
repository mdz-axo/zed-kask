//! ffmpeg subprocess wrappers for video processing.
//!
//! Detects ffmpeg at startup with graceful degradation.
//! All operations use temp directories for output files.

use std::num::NonZeroU64;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Wall-clock ceiling for one ffmpeg invocation. A wedged encoder must not
/// hold a heavy-operation slot forever; `kill_on_drop` only helps when the
/// caller future is dropped, not when the child itself stops making progress.
const DEFAULT_FFMPEG_TIMEOUT_SECS: NonZeroU64 = NonZeroU64::MIN.saturating_add(1800 - 1);
/// Wall-clock ceiling for one ffprobe invocation (metadata/keyframe scans).
const DEFAULT_FFPROBE_TIMEOUT_SECS: NonZeroU64 = NonZeroU64::MIN.saturating_add(60 - 1);
/// Upper bound on ranges in one EDL filter graph. Each range contributes a
/// trim/atrim/pad chain, so an unbounded plan would eventually exceed the
/// OS's per-argument limit before ffmpeg could run.
const MAX_TIME_PLAN_RANGES: usize = 256;

fn ffmpeg_timeout() -> Duration {
    Duration::from_secs(
        hkask_mcp_server::parse_env_warn_trimmed(
            "HKASK_MEDIA_FFMPEG_TIMEOUT_SECS",
            DEFAULT_FFMPEG_TIMEOUT_SECS,
        )
        .get(),
    )
}

fn ffprobe_timeout() -> Duration {
    Duration::from_secs(
        hkask_mcp_server::parse_env_warn_trimmed(
            "HKASK_MEDIA_FFPROBE_TIMEOUT_SECS",
            DEFAULT_FFPROBE_TIMEOUT_SECS,
        )
        .get(),
    )
}

struct RollbackOwnedOutput {
    path: PathBuf,
    armed: bool,
}

/// Cleanup-owning keyframe scratch batch. The operation directory and every
/// file FFmpeg creates inside it are removed together on success or failure.
#[derive(Debug)]
pub(crate) struct ExtractedFrames {
    directory: PathBuf,
    paths: Vec<PathBuf>,
    /// Original selected frame PTS, in seconds on the source stream timeline.
    pub(crate) timestamps_sec: Vec<f64>,
}

impl ExtractedFrames {
    pub(crate) fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.paths.len()
    }
}

impl<'a> IntoIterator for &'a ExtractedFrames {
    type Item = &'a PathBuf;
    type IntoIter = std::slice::Iter<'a, PathBuf>;

    fn into_iter(self) -> Self::IntoIter {
        self.paths.iter()
    }
}

impl Drop for ExtractedFrames {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.directory) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "hkask.mcp.media.ffmpeg",
                path = %self.directory.display(),
                %error,
                "Failed to remove keyframe scratch directory"
            ),
        }
    }
}

impl RollbackOwnedOutput {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }

    fn commit(mut self) -> PathBuf {
        self.armed = false;
        self.path.clone()
    }
}

impl Drop for RollbackOwnedOutput {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "hkask.mcp.media.ffmpeg",
                path = %self.path.display(),
                %error,
                "Failed to remove rollback-owned FFmpeg output"
            ),
        }
    }
}

/// Video metadata from `ffprobe`.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VideoProbeInfo {
    pub duration_secs: f32,
    #[serde(skip)]
    video_duration_secs: Option<f64>,
    #[serde(skip)]
    video_time_base: Option<String>,
    #[serde(skip)]
    audio_time_base: Option<String>,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    /// The audio stream's codec name ("unknown" when the input carries
    /// none) — the clip segment plan re-encodes boundary-span audio in
    /// the source's codec family so the concat demuxer's uniform-stream
    /// contract holds.
    pub audio_codec: String,
    pub fps: f32,
    pub bit_rate: u64,
    /// Whether the input carries a video stream — the stream-requirement
    /// signal the video passes degrade on (an audio-only file probes fine
    /// but has none; width/height/fps stay zero).
    pub has_video_stream: bool,
    /// Whether the input carries an audio stream — the stream-requirement
    /// signal the audio pass degrades on (a video-only file probes fine
    /// but has none).
    pub has_audio_stream: bool,
}

/// Parse only selected-frame showinfo records; no ordinal-based fallback.
fn selected_frame_timestamps(stderr: &str) -> Result<Vec<f64>, crate::MediaError> {
    let mut timestamps = Vec::new();
    for line in stderr
        .lines()
        .filter(|line| line.contains("Parsed_showinfo_") && line.contains("pts_time:"))
    {
        let value = line
            .split_once("pts_time:")
            .and_then(|(_, tail)| tail.split_whitespace().next())
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite())
            .ok_or_else(|| {
                crate::MediaError::FfmpegFailed(format!("Invalid selected frame PTS: {line}"))
            })?;
        if timestamps.last().is_some_and(|previous| *previous >= value) {
            return Err(crate::MediaError::FfmpegFailed(
                "Non-increasing selected frame PTS".into(),
            ));
        }
        timestamps.push(value);
    }
    Ok(timestamps)
}

// ── Clip segment plan (the S3 render's t9 mirror) ─────────────────────
//
// A clip of `[start, end)` over a video source decomposes like the S3
// redaction render's segment plan (`src/redaction.rs`, design §6): the
// keyframe-aligned interior GOPs stream-copy through the segment muxer —
// bit-stable frames, an exact timeline — and only the boundary spans
// that need a frame-exact cut re-encode. A `-ss`/`-to` stream copy
// produces none of it: its read starts at the keyframe at or before the
// seek point and its `-to` boundary lands reorder depth late (empirically
// pinned 2026-10-29, ffmpeg 8.0.1: `-ss 1.0 -to 2.0 -c copy` on a 1s-GOP
// H.264 B-frame source yields 12 frames, not 10).

// The concat demuxer requires the same stream time base in every part.
// MP4 otherwise derives different track clocks for copied and encoded video.
const CLIP_VIDEO_TRACK_TIMESCALE: &str = "90000";

/// Keyframe-match tolerance for a clip boundary: ffprobe's keyframe times
/// and a caller's floats can differ by float slop far under a frame
/// period. The alignment match is one-sided — the keyframe must be at or
/// before the bound (see `plan_clip_segments`).
const CLIP_KEYFRAME_MATCH_TOL: f64 = 0.001;

/// Float-slop ceiling for "the keyframe IS the bound" in the one-sided
/// alignment match: a keyframe at most this far past the bound still
/// matches. Far under the match tolerance — never a substitute for it.
const CLIP_KEYFRAME_MATCH_EPS: f64 = 1e-9;

/// Every trim/segment boundary is lowered by this much so float drift
/// between ffprobe's and ffmpeg's timestamps can only select the intended
/// frame or keyframe — the `segment_split` convention.
const CLIP_BOUNDARY_MARGIN: f64 = 0.001;

/// How one span of a clip renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClipSegmentMode {
    /// A keyframe-aligned span stream-copied by the segment muxer — its
    /// frames decode bit-identical to the source.
    StreamCopy,
    /// A boundary span re-encoded frame-exactly — a stream copy cannot cut
    /// here (it would start at the previous keyframe and overshoot the end
    /// by the reorder depth).
    Reencode,
}

/// One segment of a clip's render plan. Segments are contiguous,
/// time-ordered and half-open in frame display time.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClipPlanSegment {
    mode: ClipSegmentMode,
    start_sec: f64,
    end_sec: f64,
}

/// The resolved execution path for a video clip.
enum ClipRoute {
    /// The segment plan composes: muxer-copied spans and in-family
    /// re-encoded boundary spans, concatenated.
    Planned {
        plan: Vec<ClipPlanSegment>,
        keyframes: Vec<f64>,
        video_args: &'static [&'static str],
        audio_args: &'static [&'static str],
    },
    /// One whole-span seek re-encode — the visible degradation when the
    /// plan cannot compose.
    SeekReencode { video_args: &'static [&'static str] },
}

/// The largest keyframe time at or before `t` — the decode seek point for
/// a re-encoded span. Frame 0 is a keyframe in any decodable stream, so
/// the floor always exists (the redaction plan's floor convention).
fn clip_floor_keyframe(keyframe_times: &[f64], t: f64) -> f64 {
    keyframe_times
        .iter()
        .copied()
        .filter(|k| *k <= t)
        .fold(0.0, f64::max)
}

/// The smallest keyframe time at or after `t` (within the match
/// tolerance), or `None` past the last keyframe.
fn clip_ceil_keyframe(keyframe_times: &[f64], t: f64) -> Option<f64> {
    keyframe_times
        .iter()
        .copied()
        .filter(|k| *k >= t - CLIP_KEYFRAME_MATCH_TOL)
        .fold(None, |acc: Option<f64>, k| {
            Some(match acc {
                Some(existing) => existing.min(k),
                None => k,
            })
        })
}

/// Plan the clip's render over `[start, end)` (half-open in frame display
/// time): the copyable interior — whole GOPs strictly inside the span,
/// from the first keyframe at or after `start` to the last at or before
/// `end` — plus the boundary spans around it that re-encode. Degradation
/// is always toward more re-encoding, never toward an unsafe copy: a span
/// with no copyable interior (inside one GOP, or no keyframe at or after
/// `start`) is one whole-span re-encode.
fn plan_clip_segments(keyframe_times: &[f64], start: f64, end: f64) -> Vec<ClipPlanSegment> {
    // One-sided match (BUG 2, 2026-10-30): a bound is aligned only when its
    // keyframe is at or before it. A keyframe AFTER the bound — even within
    // the match tolerance — classifies unaligned: every copy path lands at
    // the keyframe at or before its cut, so a bound below a keyframe reads
    // from the PREVIOUS GOP's keyframe and GOP-widens the clip (reproduced
    // live: a bound 0.6ms below a keyframe on a 1s-GOP source).
    let aligned = |bound: f64| {
        keyframe_times
            .iter()
            .any(|k| *k <= bound + CLIP_KEYFRAME_MATCH_EPS && bound - *k < CLIP_KEYFRAME_MATCH_TOL)
    };
    let interior_start = if aligned(start) {
        Some(start)
    } else {
        clip_ceil_keyframe(keyframe_times, start)
    };
    let interior_end = if aligned(end) {
        end
    } else {
        clip_floor_keyframe(keyframe_times, end)
    };
    let Some(interior_start) =
        interior_start.filter(|s| *s < interior_end - CLIP_KEYFRAME_MATCH_TOL)
    else {
        return vec![ClipPlanSegment {
            mode: ClipSegmentMode::Reencode,
            start_sec: start,
            end_sec: end,
        }];
    };
    let mut plan = Vec::with_capacity(3);
    if start < interior_start - CLIP_KEYFRAME_MATCH_TOL {
        plan.push(ClipPlanSegment {
            mode: ClipSegmentMode::Reencode,
            start_sec: start,
            end_sec: interior_start,
        });
    }
    plan.push(ClipPlanSegment {
        mode: ClipSegmentMode::StreamCopy,
        start_sec: interior_start,
        end_sec: interior_end,
    });
    if interior_end < end - CLIP_KEYFRAME_MATCH_TOL {
        plan.push(ClipPlanSegment {
            mode: ClipSegmentMode::Reencode,
            start_sec: interior_end,
            end_sec: end,
        });
    }
    plan
}

/// Boundary-segment video encoder: re-encode in the source's codec family
/// so the concat demuxer's uniform-stream contract holds (the S3 pin: a
/// mixed-codec concat misdecodes the re-encoded segments entirely), with
/// the h264 arm repeating in-band parameter sets so a concatenated output
/// re-inits the decoder where a re-encoded segment begins.
///
/// `None` when the source codec has no mapped in-family encoder: a
/// stream-copied HEVC/VP9/AV1 segment cannot be concatenated with an
/// H.264 boundary segment, so the caller must degrade the whole clip to
/// the standalone seek re-encode instead of shipping a mixed-codec file.
fn clip_reencode_video_args(codec: &str) -> Option<&'static [&'static str]> {
    match codec {
        "h264" => Some(&[
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "18",
            "-x264-params",
            "repeat-headers=1",
        ]),
        "mpeg4" => Some(&["-c:v", "mpeg4"]),
        _ => None,
    }
}

/// Span audio encoder, in the source's codec family — boundary spans
/// re-encode through it and copy spans re-cut their audio exactly
/// through it (the concat demuxer's uniform-stream contract). `Some(&[])`
/// when the input carries no audio; `None` when the audio codec has no
/// mapped encoder — the clip then degrades to the one-segment
/// seek re-encode with AAC audio.
fn clip_reencode_audio_args(
    has_audio_stream: bool,
    codec: &str,
) -> Option<&'static [&'static str]> {
    if !has_audio_stream {
        return Some(&[]);
    }
    match codec {
        "aac" => Some(&["-c:a", "aac"]),
        "mp3" => Some(&["-c:a", "libmp3lame"]),
        _ => None,
    }
}

/// The one-segment degradation's video encoder — the pre-plan clip shape.
fn clip_seek_reencode_video_args(codec: &str) -> &'static [&'static str] {
    match codec {
        "mpeg4" => &["-c:v", "mpeg4"],
        _ => &["-c:v", "libx264", "-preset", "veryfast", "-crf", "18"],
    }
}

/// Resolve the clip route for a successful probe and keyframe enumeration.
/// The planned route is valid only when both the boundary video encoder and
/// the boundary audio encoder can produce the same codec the stream-copied
/// segments carry; otherwise the whole clip degrades to one standalone
/// seek re-encode.
fn clip_route_for_probe(
    probe: &VideoProbeInfo,
    keyframes: Vec<f64>,
    start: f64,
    end: f64,
) -> ClipRoute {
    let plan = plan_clip_segments(&keyframes, start, end);
    match (
        clip_reencode_video_args(&probe.codec),
        clip_reencode_audio_args(probe.has_audio_stream, &probe.audio_codec),
    ) {
        (Some(video_args), Some(audio_args)) => ClipRoute::Planned {
            plan,
            keyframes,
            video_args,
            audio_args,
        },
        _ => ClipRoute::SeekReencode {
            video_args: clip_seek_reencode_video_args(&probe.codec),
        },
    }
}

/// Remove a clip-owned intermediate, tolerating absence (a missing file is
/// already clean) and warning on real failures — the rollback hygiene of
/// `RollbackOwnedOutput`'s drop, for files a caller never sees.
fn discard_clip_intermediate(path: &std::path::Path) {
    if let Err(error) = std::fs::remove_file(path) {
        if error.kind() == std::io::ErrorKind::NotFound {
            return;
        }
        tracing::warn!(
            target: "hkask.mcp.media.ffmpeg",
            path = %path.display(),
            %error,
            "Failed to remove clip intermediate"
        );
    }
}

/// The PCM encoder for a WAV output: the source's own sample format when it
/// is one a WAV container carries, otherwise 16-bit.
fn wav_pcm_codec(source_audio_codec: Option<&str>) -> &'static str {
    match source_audio_codec {
        Some("pcm_u8") => "pcm_u8",
        Some("pcm_s24le") => "pcm_s24le",
        Some("pcm_s32le") => "pcm_s32le",
        Some("pcm_f32le") => "pcm_f32le",
        Some("pcm_f64le") => "pcm_f64le",
        _ => "pcm_s16le",
    }
}

/// What ffmpeg said about a failure, without its startup banner. The
/// banner (version, build configuration, library versions) is two to
/// three kilobytes printed before any work; the cause is in the lines
/// after it.
fn failure_text(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .filter(|line| {
            !(line.starts_with("ffmpeg version ")
                || line.starts_with("  built with ")
                || line.starts_with("  configuration: ")
                || line.starts_with("  lib"))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A value for one option of one filter, escaped at both levels ffmpeg
/// parses: the option list (`\`, `'`, `:`) and then the filter graph
/// (`\`, `'`, `[`, `]`, `,`, `;`).
fn filter_option_value(value: &str) -> String {
    let mut option = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\\' | '\'' | ':') {
            option.push('\\');
        }
        option.push(character);
    }
    let mut graph = String::with_capacity(option.len());
    for character in option.chars() {
        if matches!(character, '\\' | '\'' | '[' | ']' | ',' | ';') {
            graph.push('\\');
        }
        graph.push(character);
    }
    graph
}

/// Where a caption is drawn, as the `y` expression of the drawtext filter
/// (y grows downward from the top edge).
pub const CAPTION_POSITIONS: [&str; 3] = ["top", "center", "bottom"];

/// ffmpeg runner with availability detection.
#[derive(Debug, Clone)]
pub struct FfmpegRunner {
    pub available: bool,
    ffmpeg_path: String,
    temp_dir: PathBuf,
}

impl Drop for FfmpegRunner {
    fn drop(&mut self) {
        // Clean up accumulated temp files on server shutdown.
        match std::fs::remove_dir_all(&self.temp_dir) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => tracing::warn!(
                target: "hkask.mcp.media.ffmpeg",
                path = %self.temp_dir.display(),
                %error,
                "Failed to remove FFmpeg runner temp directory"
            ),
        }
    }
}

impl FfmpegRunner {
    /// The runner's per-instance intermediate directory — its unique
    /// subdirectory under the shared `hkask-media` temp root. The hermetic
    /// observation scope for tests asserting which files an operation left
    /// behind: the shared root is written by every concurrent runner on
    /// the machine (parallel tests, live servers), so observing the root
    /// turns a cleanup assertion into a race against unrelated processes.
    pub fn temp_dir(&self) -> &std::path::Path {
        &self.temp_dir
    }

    /// Detect ffmpeg on PATH. Returns a runner with `available` set accordingly.
    /// Cleans up leftover temp files from previous crashed sessions.
    pub fn detect() -> Self {
        let ffmpeg_path = "ffmpeg".to_string();
        let available = {
            #[allow(clippy::disallowed_methods)]
            {
                let mut cmd = std::process::Command::new(&ffmpeg_path);
                cmd.env_clear();
                if let Some(sys_path) = std::env::var_os("PATH") {
                    cmd.env("PATH", sys_path);
                }
                cmd.arg("-version")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                let spawned = super::spawn_probe(&mut cmd);
                match spawned {
                    Ok(mut child) => {
                        match super::wait_for_probe_child(
                            &mut child,
                            super::PROCESS_DETECTION_TIMEOUT,
                        ) {
                            Ok(Some(status)) => status.success(),
                            Ok(None) => {
                                tracing::warn!(
                                    target: "hkask.mcp.media.ffmpeg",
                                    "ffmpeg -version timed out — video tools will be unavailable"
                                );
                                false
                            }
                            Err(error) => {
                                tracing::warn!(
                                    target: "hkask.mcp.media.ffmpeg",
                                    %error,
                                    "ffmpeg -version could not be waited on"
                                );
                                false
                            }
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "hkask.mcp.media.ffmpeg",
                            %error,
                            "ffmpeg -version could not be spawned — video tools will be unavailable"
                        );
                        false
                    }
                }
            }
        };

        let temp_dir = Self::fresh_temp_dir();
        Self::cleanup_stale_temp_dirs();

        if available {
            tracing::info!(target: "hkask.mcp.media.ffmpeg", "ffmpeg detected");
        } else {
            tracing::warn!(target: "hkask.mcp.media.ffmpeg", "ffmpeg not found — video tools will be unavailable");
        }

        Self {
            available,
            ffmpeg_path,
            temp_dir,
        }
    }

    /// A runner with the same binary and availability as `self` but a fresh
    /// per-instance scratch directory.
    ///
    /// Per-job workers need their own directory: cloning the server runner
    /// would share a directory whose `Drop` cleanup can delete sibling work.
    /// Re-running `detect()` would re-spawn `ffmpeg -version` on the async
    /// runtime for every job, so the detected binary is reused instead.
    pub(crate) fn with_fresh_temp_dir(&self) -> Self {
        Self {
            available: self.available,
            ffmpeg_path: self.ffmpeg_path.clone(),
            temp_dir: Self::fresh_temp_dir(),
        }
    }

    /// Allocate a fresh per-runner scratch directory under the shared
    /// `hkask-media` temp root.
    ///
    /// Concurrent runners (parallel tests, multiple live servers) must not
    /// share output paths: a shared dir made the stale cleanup and the
    /// `Drop` removal racy against live renders in other runners (a
    /// sibling's cleanup could delete the output directory mid-render,
    /// failing ffmpeg with a missing parent directory).
    fn fresh_temp_dir() -> PathBuf {
        std::env::temp_dir()
            .join("hkask-media")
            .join(uuid::Uuid::new_v4().to_string())
    }

    /// Remove scratch directories left by crashed sessions (older than a
    /// day). Startup-only: never wipe the root, since live runners keep
    /// their subdirectories there.
    fn cleanup_stale_temp_dirs() {
        let root = std::env::temp_dir().join("hkask-media");
        let Ok(entries) = std::fs::read_dir(&root) else {
            return;
        };
        let stale_before = std::time::SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(86_400))
            .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        for entry in entries.flatten() {
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if modified < stale_before
                    && let Err(error) = std::fs::remove_dir_all(entry.path())
                    && error.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!(
                        target: "hkask.mcp.media.ffmpeg",
                        path = %entry.path().display(),
                        %error,
                        "Failed to remove stale FFmpeg temp directory"
                    );
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn with_binary(ffmpeg_path: String, temp_dir: PathBuf) -> Self {
        Self {
            available: true,
            ffmpeg_path,
            temp_dir,
        }
    }

    /// Ensure the temp directory exists.
    fn ensure_temp_dir(&self) -> Result<(), crate::MediaError> {
        std::fs::create_dir_all(&self.temp_dir)
            .map_err(|e| crate::MediaError::Io(format!("Failed to create temp dir: {}", e)))
    }

    /// Generate a unique output path in the temp directory.
    fn output_path(&self, extension: &str) -> PathBuf {
        let name = uuid::Uuid::new_v4().to_string();
        self.temp_dir.join(format!("{}.{}", name, extension))
    }

    /// Run a configured ffmpeg command to completion, surfacing ffmpeg's
    /// own stderr in the failure. Never `status()` with piped stdio:
    /// tokio's `status()` drops the piped read ends ("ensure we close
    /// any stdio handles"), so the child's first stderr write — ffmpeg's
    /// startup banner — hits a closed pipe and the process dies of
    /// SIGPIPE before doing any work. Observed live as "exit code: None"
    /// with an empty output directory on every video render. `output()`
    /// drains the pipes instead, and its captured stderr becomes the
    /// failure reason.
    ///
    /// The child is killed when this future is dropped: a cancelled job or
    /// an abandoned call otherwise leaves ffmpeg encoding for nobody, and
    /// it outlived the server itself.
    /// Remove provider/database credential variables from child ffmpeg/ffprobe
    /// environments so untrusted media inputs or external libraries cannot
    /// observe ambient secrets.
    fn scrub_child_env(command: &mut Command) {
        for var in [
            "OPENROUTER_API_KEY",
            "DEEPINFRA_API_KEY",
            "HKASK_SERPAPI_API_KEY",
            "HKASK_DB_PASSPHRASE",
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
        ] {
            command.env_remove(var);
        }
    }

    async fn run_to_completion(
        command: Command,
        what: &'static str,
    ) -> Result<(), crate::MediaError> {
        Self::run_to_completion_with_timeout(command, what, ffmpeg_timeout()).await
    }

    async fn run_output_with_timeout(
        mut command: Command,
        what: &'static str,
        timeout: Duration,
    ) -> Result<std::process::Output, crate::MediaError> {
        Self::scrub_child_env(&mut command);
        match tokio::time::timeout(timeout, command.kill_on_drop(true).output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(crate::MediaError::FfmpegFailed(format!(
                "ffmpeg {what} spawn failed: {e}"
            ))),
            Err(_) => Err(crate::MediaError::FfmpegFailed(format!(
                "ffmpeg {what} timed out after {}s",
                timeout.as_secs()
            ))),
        }
    }

    async fn run_to_completion_with_timeout(
        command: Command,
        what: &'static str,
        timeout: Duration,
    ) -> Result<(), crate::MediaError> {
        let output = Self::run_output_with_timeout(command, what, timeout).await?;
        if !output.status.success() {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "ffmpeg {what} failed with status {}: {}",
                output.status,
                failure_text(&output.stderr)
            )));
        }
        Ok(())
    }

    /// Run ffprobe under the same wall-clock discipline as ffmpeg, with the
    /// credential-scrubbed child environment.
    async fn run_ffprobe_bounded(
        mut command: Command,
        what: &'static str,
    ) -> Result<std::process::Output, crate::MediaError> {
        Self::scrub_child_env(&mut command);
        let timeout = ffprobe_timeout();
        match tokio::time::timeout(timeout, command.kill_on_drop(true).output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(crate::MediaError::Io(format!(
                "ffprobe {what} spawn failed: {e}"
            ))),
            Err(_) => Err(crate::MediaError::Io(format!(
                "ffprobe {what} timed out after {}s",
                timeout.as_secs()
            ))),
        }
    }

    /// Write the concat list and run FFmpeg's concat demuxer with stream
    /// copy into `output`. List formatting stays at the call site — video
    /// entries escape embedded quotes, audio entries do not.
    async fn concat_via_list(
        &self,
        list_path: &RollbackOwnedOutput,
        list_content: &str,
        output: &RollbackOwnedOutput,
        label: &'static str,
    ) -> Result<(), crate::MediaError> {
        std::fs::write(list_path.path(), list_content)
            .map_err(|e| crate::MediaError::Io(format!("Failed to write concat list: {e}")))?;
        let mut command = Command::new(&self.ffmpeg_path);
        command
            .arg("-protocol_whitelist")
            .arg("file,pipe")
            .arg("-f")
            .arg("concat")
            .arg("-safe")
            .arg("0")
            .arg("-i")
            .arg(list_path.path())
            .arg("-c")
            .arg("copy")
            .arg(output.path());
        Self::run_to_completion(command, label).await
    }

    /// Probe a video file for metadata (duration, width, height, codec, fps).
    /// Uses `ffprobe` (bundled with ffmpeg) with JSON output.
    /// Build an `ffmpeg` command restricted to local `file,pipe` protocols so
    /// untrusted media inputs cannot trigger network/HLS/redirect SSRF (SEC-04).
    fn ffmpeg_cmd(&self) -> Command {
        let mut command = Command::new(&self.ffmpeg_path);
        command.arg("-protocol_whitelist").arg("file,pipe");
        command
    }

    /// Build an `ffprobe` command restricted to local `file,pipe` protocols (SEC-04).
    fn ffprobe_cmd() -> Command {
        let mut command = Command::new("ffprobe");
        command.arg("-protocol_whitelist").arg("file,pipe");
        command
    }

    pub async fn probe(&self, input: &str) -> Result<VideoProbeInfo, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        // ffprobe is typically at the same path as ffmpeg with "probe" suffix,
        // or in the same directory. Try "ffprobe" on PATH.
        let mut command = Self::ffprobe_cmd();
        command
            .arg("-v")
            .arg("error")
            .arg("-print_format")
            .arg("json")
            .arg("-show_format")
            .arg("-show_streams")
            .arg("-i")
            .arg(input);
        let output = Self::run_ffprobe_bounded(command, "probe").await?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            // A local file that exists and that ffprobe cannot read is not
            // media: the caller named the wrong file. A missing file and
            // an unreachable URL keep ffprobe's own account.
            let local = input.strip_prefix("file://").unwrap_or(input);
            if crate::is_local_media_path(input) && std::path::Path::new(local).is_file() {
                return Err(crate::MediaError::NotMedia {
                    input: input.to_string(),
                    reason: said.lines().last().unwrap_or("no stream found").to_string(),
                });
            }
            return Err(crate::MediaError::Io(format!(
                "ffprobe exited with status {}: {said}",
                output.status
            )));
        }
        let json: serde_json::Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| crate::MediaError::Io(format!("ffprobe JSON parse: {e}")))?;
        // Extract the first video stream. Embedded cover art is a still
        // picture ffprobe lists as a video stream flagged `attached_pic`:
        // an mp3 or m4a carrying one is an audio recording, so it is not
        // the recording's video.
        let streams = json.get("streams").and_then(|s| s.as_array());
        let video_stream = streams.and_then(|s| {
            s.iter().find(|st| {
                st.get("codec_type").and_then(|t| t.as_str()) == Some("video")
                    && st
                        .get("disposition")
                        .and_then(|d| d.get("attached_pic"))
                        .and_then(|flag| flag.as_i64())
                        != Some(1)
            })
        });
        let audio_stream = streams.and_then(|s| {
            s.iter()
                .find(|st| st.get("codec_type").and_then(|t| t.as_str()) == Some("audio"))
        });
        let format = json.get("format");
        // Fail-closed: duration anchors layers_store validation and every
        // pass's planning horizon — an absent or unparseable value is a
        // typed error, never a fabricated 0.0 (card a3b79378).
        let duration = Self::parse_container_duration(input, format)?;
        let width = video_stream
            .and_then(|s| s.get("width"))
            .and_then(|w| w.as_u64())
            .unwrap_or(0) as u32;
        let height = video_stream
            .and_then(|s| s.get("height"))
            .and_then(|h| h.as_u64())
            .unwrap_or(0) as u32;
        let codec = video_stream
            .and_then(|s| s.get("codec_name"))
            .and_then(|c| c.as_str())
            .unwrap_or("unknown")
            .to_string();
        let audio_codec = audio_stream
            .and_then(|s| s.get("codec_name"))
            .and_then(|c| c.as_str())
            .unwrap_or("unknown")
            .to_string();
        let fps = video_stream
            .and_then(|s| s.get("r_frame_rate"))
            .and_then(|r| r.as_str())
            .and_then(|s| {
                let parts: Vec<&str> = s.split('/').collect();
                if parts.len() == 2 {
                    let num: f64 = parts[0].parse().ok()?;
                    let den: f64 = parts[1].parse().ok()?;
                    if den != 0.0 { Some(num / den) } else { None }
                } else {
                    None
                }
            })
            .unwrap_or(0.0);
        let bit_rate = format
            .and_then(|f| f.get("bit_rate"))
            .and_then(|b| b.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let time_base = |stream: Option<&serde_json::Value>| {
            let value = stream?.get("time_base")?.as_str()?;
            let (numerator, denominator) = value.split_once('/')?;
            (numerator.parse::<u32>().ok()? > 0 && denominator.parse::<u32>().ok()? > 0)
                .then(|| value.to_owned())
        };
        Ok(VideoProbeInfo {
            video_time_base: time_base(video_stream),
            audio_time_base: time_base(audio_stream),
            duration_secs: duration as f32,
            video_duration_secs: video_stream
                .and_then(|stream| stream.get("duration"))
                .and_then(|value| value.as_str())
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|duration| duration.is_finite() && *duration > 0.0),
            width,
            height,
            codec,
            audio_codec,
            fps: fps as f32,
            bit_rate,
            has_video_stream: video_stream.is_some(),
            has_audio_stream: audio_stream.is_some(),
        })
    }

    /// Fail-closed container-duration parse: an absent, non-string, or
    /// unparseable `format.duration` is a typed error, never a silent
    /// `0.0` — the fabricated zero is the poison value that anchored
    /// `layers_store` validation and every pass's planning horizon
    /// (research card a3b79378's measured verdict: fail-closed; the
    /// Option-duration alternative serves a container class measured at
    /// zero incidence in this operator's library).
    fn parse_container_duration(
        input: &str,
        format: Option<&serde_json::Value>,
    ) -> Result<f64, crate::MediaError> {
        let raw = format
            .and_then(|f| f.get("duration"))
            .and_then(|d| d.as_str())
            .ok_or_else(|| crate::MediaError::DurationUnavailable {
                input: input.to_string(),
                reason: "format.duration is absent or not a string".to_string(),
            })?;
        raw.parse::<f64>()
            .map_err(|_| crate::MediaError::DurationUnavailable {
                input: input.to_string(),
                reason: format!("format.duration {raw:?} does not parse as seconds"),
            })
    }

    /// Trim media to specified start/end times, half-open in frame display
    /// time. The route follows the streams the file holds, never its name:
    /// a recording without a video stream is cut by [`FfmpegRunner::audio_trim`]
    /// (PCM wav, on the sample, in the source's own sample format); every
    /// other input publishes an mp4 through the S3 segment plan — the
    /// keyframe-aligned interior GOPs stream-copy through the segment muxer
    /// (bit-stable video), only the boundary spans that need a frame-exact
    /// video cut re-encode, and every span's audio re-cuts exactly from
    /// the source in its codec family so the composed timeline opens at
    /// the encoder priming and plays true length (2026-10-30: the plain
    /// `-ss`/`-to` stream copy this replaced overshoots the requested end
    /// by the B-frame reorder depth, and the muxer part's raw-offset audio
    /// opened part-led reels ~0.19s late — the t9 EDL render's timeline
    /// drift; the publication path then infers the right asset kind from
    /// the container, 2026-10-27: the Media tab's trim serves both media
    /// kinds through this one path).
    pub async fn clip(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
    ) -> Result<PathBuf, crate::MediaError> {
        self.clip_bounded(input, start_sec, end_sec)
            .await
            .map(|(output, _end_sec)| output)
    }

    /// [`FfmpegRunner::clip`], also returning the end of the range that was
    /// cut: the requested end, or the end of the media when the request ran
    /// past it. A caller that reports the clip's length needs it — a 5 s to
    /// 60 s request on a 6 s recording is a one-second clip, not 55.
    pub async fn clip_bounded(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
    ) -> Result<(PathBuf, f32), crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        match self.probe(input).await {
            // The caller named a file that is not media.
            Err(error @ crate::MediaError::NotMedia { .. }) => Err(error),
            // A range that starts past the end cuts nothing: ffmpeg exits 0
            // and writes a container with no stream, which was published
            // as a finished clip.
            Ok(probe) if start_sec >= probe.duration_secs => {
                Err(crate::MediaError::RangeOutsideMedia {
                    input: input.to_string(),
                    start_sec,
                    duration_secs: probe.duration_secs,
                })
            }
            Ok(probe) => {
                let end_sec = end_sec.min(probe.duration_secs);
                let output = if probe.has_video_stream {
                    self.ensure_temp_dir()?;
                    self.clip_video(input, start_sec, end_sec, Ok(probe))
                        .await?
                } else {
                    self.audio_trim_probed(input, start_sec, end_sec, Some(&probe))
                        .await?
                };
                Ok((output, end_sec))
            }
            // The probe is best-effort (see `clip_video`).
            probe @ Err(_) => {
                self.ensure_temp_dir()?;
                let output = self.clip_video(input, start_sec, end_sec, probe).await?;
                Ok((output, end_sec))
            }
        }
    }

    /// Render an ordered time plan in one ffmpeg filter graph. Every range
    /// is trimmed from the same input timeline, audio and video are snapped
    /// to the same frame boundary and padded to a common whole-frame segment
    /// span, and the concat filter joins them before one encode. Independent
    /// clip priming and per-stream duration rounding therefore cannot become
    /// A/V offsets at the joins. This is the EDL render path; `clip` +
    /// `concat` remains available for callers that explicitly want
    /// stream-copy joins.
    pub async fn render_time_plan_single_pass(
        &self,
        input: &str,
        plan: &[(f64, f64)],
        probe: &VideoProbeInfo,
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        if plan.is_empty() {
            return Err(crate::MediaError::FfmpegFailed(
                "time plan is empty — nothing to render".to_string(),
            ));
        }
        if plan.len() > MAX_TIME_PLAN_RANGES {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "time plan has {} ranges; the maximum is {MAX_TIME_PLAN_RANGES}",
                plan.len()
            )));
        }
        let has_audio = probe.has_audio_stream;
        let fps = f64::from(probe.fps);
        let frame_duration = if fps > 0.0 { 1.0 / fps } else { 0.0 };
        let mut filter = String::new();
        let mut concat_inputs = String::new();
        for (index, &(start, end)) in plan.iter().enumerate() {
            if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
                return Err(crate::MediaError::FfmpegFailed(format!(
                    "invalid time-plan range {start}..{end}"
                )));
            }
            // Both streams must occupy the same whole-frame segment span.
            // Without this, concat advances video and audio by their own
            // rounded durations and a one-frame offset appears at joins.
            // Snap both streams to the same frame boundary: floor for the
            // start (never clips a word onset), ceil for the end.
            let requested = end - start;
            let (video_trim, audio_trim, segment_duration) = if fps > 0.0 {
                let start_frame = (start * fps).floor() as u64;
                let end_frame = ((end * fps).ceil() as u64).max(start_frame + 1);
                let snapped_start = start_frame as f64 / fps;
                let snapped_end = end_frame as f64 / fps;
                (
                    format!("trim=start_frame={start_frame}:end_frame={end_frame}"),
                    format!("atrim=start={snapped_start:.6}:end={snapped_end:.6}"),
                    (end_frame - start_frame) as f64 / fps,
                )
            } else {
                (
                    format!("trim=start={start:.3}:end={end:.3}"),
                    format!("atrim=start={start:.3}:end={end:.3}"),
                    requested,
                )
            };
            let video_pad = if frame_duration > 0.0 {
                format!(",tpad=stop_mode=clone:stop_duration={frame_duration:.6}")
            } else {
                String::new()
            };
            filter.push_str(&format!(
                "[0:v]{video_trim},setpts=PTS-STARTPTS{video_pad},trim=duration={segment_duration:.6},setpts=PTS-STARTPTS[v{index}];"
            ));
            concat_inputs.push_str(&format!("[v{index}]"));
            if has_audio {
                filter.push_str(&format!(
                    "[0:a]{audio_trim},asetpts=PTS-STARTPTS,apad=whole_dur={segment_duration:.6},atrim=duration={segment_duration:.6},asetpts=PTS-STARTPTS[a{index}];"
                ));
                concat_inputs.push_str(&format!("[a{index}]"));
            }
        }
        if has_audio {
            filter.push_str(&format!(
                "{concat_inputs}concat=n={}:v=1:a=1[vout][aout]",
                plan.len()
            ));
        } else {
            filter.push_str(&format!(
                "{concat_inputs}concat=n={}:v=1:a=0[vout]",
                plan.len()
            ));
        }
        self.ensure_temp_dir()?;
        let output = RollbackOwnedOutput::new(self.output_path("mp4"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-i")
            .arg(input)
            .arg("-filter_complex")
            .arg(&filter)
            .arg("-map")
            .arg("[vout]");
        if has_audio {
            command.arg("-map").arg("[aout]");
        }
        for arg in clip_seek_reencode_video_args(&probe.codec) {
            command.arg(arg);
        }
        if has_audio {
            command.arg("-c:a").arg("aac");
        }
        command
            .arg("-video_track_timescale")
            .arg(CLIP_VIDEO_TRACK_TIMESCALE)
            .arg(output.path());
        Self::run_to_completion(command, "single-pass time plan").await?;
        let output = output.commit();
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            ranges = plan.len(),
            output = %output.display(),
            "Time plan rendered in one filter graph"
        );
        Ok(output)
    }

    /// The video clip: resolve the segment plan, then produce its segments
    /// and compose them. Every resolution failure degrades toward more
    /// re-encoding, never toward an unsafe copy (the S3 degradation
    /// direction): a failed probe or keyframe enumeration, or an audio
    /// codec with no in-family encoder for boundary spans, collapses the
    /// plan to one whole-span seek re-encode. A composed clip that misses
    /// its duration also retries in a single pass rather than publishing
    /// a clip that does not match the requested window.
    async fn clip_video(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
        probe: Result<VideoProbeInfo, crate::MediaError>,
    ) -> Result<PathBuf, crate::MediaError> {
        let start = f64::from(start_sec).max(0.0);
        let end = f64::from(end_sec);
        let route = match probe.as_ref() {
            Ok(probe) => match self.video_keyframe_times(input).await {
                Ok(keyframes) => clip_route_for_probe(probe, keyframes, start, end),
                Err(_) => ClipRoute::SeekReencode {
                    video_args: clip_seek_reencode_video_args(&probe.codec),
                },
            },
            // The probe is best-effort: a missing input reports its real
            // cause from the re-encode command's own ffmpeg run (the
            // rollback test's contract), and a machine without ffprobe
            // still clips — re-encoded, never a bleeding copy.
            Err(_) => ClipRoute::SeekReencode {
                video_args: clip_seek_reencode_video_args(""),
            },
        };
        match route {
            ClipRoute::SeekReencode { video_args } => {
                let output = self
                    .clip_seek_reencode(input, start, end, video_args)
                    .await?;
                if let Ok(source) = probe.as_ref() {
                    let output = RollbackOwnedOutput::new(output);
                    self.check_video_clip_duration(output.path(), end - start, source.fps)
                        .await?;
                    Ok(output.commit())
                } else {
                    Ok(output)
                }
            }
            ClipRoute::Planned {
                plan,
                keyframes,
                video_args,
                audio_args,
            } => {
                let mut segment_paths = Vec::with_capacity(plan.len());
                for segment in &plan {
                    let produced = match segment.mode {
                        ClipSegmentMode::StreamCopy => {
                            self.clip_stream_copy_span(
                                input,
                                segment.start_sec,
                                segment.end_sec,
                                audio_args,
                            )
                            .await
                        }
                        ClipSegmentMode::Reencode => {
                            let seek = clip_floor_keyframe(&keyframes, segment.start_sec);
                            self.clip_trim_reencode(
                                input,
                                segment.start_sec,
                                segment.end_sec,
                                seek,
                                video_args,
                                audio_args,
                            )
                            .await
                        }
                    };
                    match produced {
                        Ok(path) => segment_paths.push(path),
                        Err(error) => {
                            // Earlier segments are already-promoted artifacts;
                            // a later failure must not strand them in the
                            // runner's long-lived temp directory.
                            for path in &segment_paths {
                                discard_clip_intermediate(path);
                            }
                            return Err(error);
                        }
                    }
                }
                let output = match segment_paths.as_slice() {
                    [only] => Ok(only.clone()),
                    _ => {
                        let sources = segment_paths
                            .iter()
                            .map(|path| path.to_string_lossy().into_owned())
                            .collect::<Vec<_>>();
                        let concatenated = self.concat(&sources).await;
                        for path in &segment_paths {
                            discard_clip_intermediate(path);
                        }
                        concatenated
                    }
                };
                let output = output.map(RollbackOwnedOutput::new);
                let source = probe.as_ref().map_err(|error| {
                    crate::MediaError::FfmpegFailed(format!(
                        "Clip plan has no source probe: {error}"
                    ))
                })?;
                let checked = match output {
                    Ok(output) => self
                        .check_video_clip_duration(output.path(), end - start, source.fps)
                        .await
                        .map(|()| output),
                    Err(error) => Err(error),
                };
                let output = match checked {
                    Ok(output) => output.commit(),
                    Err(error) => {
                        tracing::warn!(target: "hkask.mcp.media.ffmpeg", %error, "Segmented clip failed join or duration check; retrying without stream copy");
                        let retry = self
                            .clip_seek_reencode(
                                input,
                                start,
                                end,
                                clip_seek_reencode_video_args(&source.codec),
                            )
                            .await?;
                        let retry = RollbackOwnedOutput::new(retry);
                        self.check_video_clip_duration(retry.path(), end - start, source.fps)
                            .await?;
                        return Ok(retry.commit());
                    }
                };
                let reencoded_segments = plan
                    .iter()
                    .filter(|segment| segment.mode == ClipSegmentMode::Reencode)
                    .count();
                tracing::info!(
                    target: "hkask.mcp.media.ffmpeg",
                    input = %input,
                    duration = end - start,
                    reencoded_segments,
                    stream_copied_segments = plan.len() - reencoded_segments,
                    output = %output.display(),
                    "Media clipped"
                );
                Ok(output)
            }
        }
    }

    async fn check_video_clip_duration(
        &self,
        path: &std::path::Path,
        requested: f64,
        fps: f32,
    ) -> Result<(), crate::MediaError> {
        let measured = self.probe(&path.to_string_lossy()).await?;
        // Frame quantization and audio priming can shift the container end.
        let tolerance = if fps > 0.0 {
            (2.0 / f64::from(fps)).max(0.05)
        } else {
            0.1
        };
        let matches = |duration: f64| (duration - requested).abs() <= tolerance;
        if !matches(f64::from(measured.duration_secs))
            || !measured.video_duration_secs.is_some_and(matches)
        {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "Expected a {requested:.3}s video clip; container duration {:.3}s, video duration {:?}s",
                measured.duration_secs, measured.video_duration_secs,
            )));
        }
        Ok(())
    }

    /// Re-encode both tracks over the same input window. Stream-copying
    /// audio here would leave packet-boundary preroll from the input seek.
    async fn clip_seek_reencode(
        &self,
        input: &str,
        start: f64,
        end: f64,
        video_args: &'static [&'static str],
    ) -> Result<PathBuf, crate::MediaError> {
        let output = RollbackOwnedOutput::new(self.output_path("mp4"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{start:.3}"))
            .arg("-i")
            .arg(input)
            .arg("-t")
            .arg(format!("{:.3}", end - start))
            .arg("-map")
            .arg("0:v:0")
            .arg("-map")
            .arg("0:a:0?");
        for arg in video_args {
            command.arg(arg);
        }
        command
            .arg("-c:a")
            .arg("aac")
            .arg("-video_track_timescale")
            .arg(CLIP_VIDEO_TRACK_TIMESCALE)
            .arg(output.path());
        Self::run_to_completion(command, "clip re-encode").await?;
        let output = output.commit();
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            start = start,
            end = end,
            output = %output.display(),
            "Clip span seek re-encoded"
        );
        Ok(output)
    }

    /// Stream-copy the keyframe-aligned span `[start, end)` out of
    /// `input` as one segment-muxer part — the S3 copy primitive — with
    /// the span's audio re-cut exactly from the source. The muxer
    /// parts tile the source exactly (a `-ss`/`-to` copy cannot extract
    /// a span: its video read overshoots by the reorder depth and its
    /// audio seek lands whole frames off); this span is the part between
    /// the two boundaries, and every other part is discarded. The
    /// part's video is exact and bit-stable, but its audio track —
    /// window-exact in content — is stored at a negative raw offset
    /// (~0.19s on H.264/AAC fixtures, 2026-10-30), elst-compensated
    /// standalone yet surfaced as a composed timeline's baseline: a
    /// part-led reel opens ~0.19s late and its container duration
    /// overstates the Keep op by the same amount (pinned 3.51s for a
    /// 3.3s op). [`FfmpegRunner::clip_span_exact_audio`] re-cuts the
    /// audio under the copied video, storing it raw-zero-based so the
    /// composed timeline opens at the encoder priming and plays true
    /// length. `audio_args` empty means the input carries no audio:
    /// the part alone is the span (video-only parts have no raw
    /// offset).
    async fn clip_stream_copy_span(
        &self,
        input: &str,
        start: f64,
        end: f64,
        audio_args: &'static [&'static str],
    ) -> Result<PathBuf, crate::MediaError> {
        let from_zero = start <= CLIP_KEYFRAME_MATCH_TOL;
        let boundaries: Vec<f64> = if from_zero {
            vec![end]
        } else {
            vec![start, end]
        };
        let parts = self.segment_split(input, &boundaries).await?;
        let wanted_index = usize::from(!from_zero);
        if parts.len() != boundaries.len() + 1 {
            for part in &parts {
                discard_clip_intermediate(part);
            }
            return Err(crate::MediaError::FfmpegFailed(format!(
                "the segment split produced {} parts for the [{start:.3}s, {end:.3}s) span \
                 — the keyframe boundaries diverged; refusing a misaligned clip",
                parts.len()
            )));
        }
        let mut wanted = None;
        for (index, part) in parts.into_iter().enumerate() {
            if index == wanted_index {
                wanted = Some(part);
            } else {
                discard_clip_intermediate(&part);
            }
        }
        let part = wanted.ok_or_else(|| {
            crate::MediaError::FfmpegFailed(
                "the segment split is missing the planned clip part".to_string(),
            )
        })?;
        if audio_args.is_empty() {
            return Ok(part);
        }
        let aligned = self
            .clip_span_exact_audio(input, &part, start, end, audio_args)
            .await;
        discard_clip_intermediate(&part);
        aligned
    }

    /// Re-cut the span's audio exactly from `input` and mux it under the
    /// part's stream-copied video — the copy span's timeline-alignment
    /// step. The audio comes from the same exact-window trim the boundary
    /// spans use: the input seek lands at the span start (a keyframe),
    /// atrim selects `[start, end)` in seek-relative time with the
    /// segment-split margin convention, and asetpts zero-bases the
    /// result so the span file stores both streams raw-zero-based —
    /// no edit-list compensation for a concat to drop. The video stays
    /// the part's bit-stable stream copy; the audio re-encodes in the
    /// source's codec family.
    async fn clip_span_exact_audio(
        &self,
        input: &str,
        part: &std::path::Path,
        start: f64,
        end: f64,
        audio_args: &'static [&'static str],
    ) -> Result<PathBuf, crate::MediaError> {
        let rel_start = -CLIP_BOUNDARY_MARGIN;
        let rel_end = end - start - CLIP_BOUNDARY_MARGIN;
        let filter_complex =
            format!("[1:a]atrim=start={rel_start:.3}:end={rel_end:.3},asetpts=PTS-STARTPTS[aout]");
        let output = RollbackOwnedOutput::new(self.output_path("mp4"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-i")
            .arg(part)
            .arg("-ss")
            .arg(format!("{start:.3}"))
            .arg("-i")
            .arg(input)
            .arg("-filter_complex")
            .arg(&filter_complex)
            .arg("-map")
            .arg("0:v:0")
            .arg("-c:v")
            .arg("copy")
            .arg("-map")
            .arg("[aout]");
        for arg in audio_args {
            command.arg(arg);
        }
        command
            .arg("-video_track_timescale")
            .arg(CLIP_VIDEO_TRACK_TIMESCALE)
            .arg(output.path());
        Self::run_to_completion(command, "clip span audio align").await?;
        let output = output.commit();
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            span_start = start,
            span_end = end,
            output = %output.display(),
            "Clip span audio re-cut exactly under the copied video"
        );
        Ok(output)
    }

    /// Re-encode the exact span `[start, end)` of `input` — the frame-exact
    /// boundary segment. The input seek lands at `seek` (the keyframe at
    /// or before the span start, so the decode covers the whole span),
    /// and the trim/atrim filters select the span in seek-relative time;
    /// setpts zero-bases both streams so the segment composes in a concat
    /// with no edit-list offset to drift (empirically pinned 2026-10-30:
    /// the input-seek audio copy this replaced lands its first packet at
    /// a negative timestamp, and the composed muxer then shifts the whole
    /// timeline by the reorder depth). Both window edges are lowered by
    /// [`CLIP_BOUNDARY_MARGIN`] — the segment-split convention — so
    /// timestamp float drift can only select the intended frames. Video
    /// re-encodes in the source's codec family; audio (when present)
    /// re-encodes in its family too, exactly windowed.
    async fn clip_trim_reencode(
        &self,
        input: &str,
        start: f64,
        end: f64,
        seek: f64,
        video_args: &'static [&'static str],
        audio_args: &'static [&'static str],
    ) -> Result<PathBuf, crate::MediaError> {
        let rel_start = start - seek - CLIP_BOUNDARY_MARGIN;
        let rel_end = end - seek - CLIP_BOUNDARY_MARGIN;
        let has_audio = !audio_args.is_empty();
        let mut filter_complex =
            format!("[0:v]trim=start={rel_start:.3}:end={rel_end:.3},setpts=PTS-STARTPTS[vout]");
        if has_audio {
            filter_complex.push_str(&format!(
                ";[0:a]atrim=start={rel_start:.3}:end={rel_end:.3},asetpts=PTS-STARTPTS[aout]"
            ));
        }
        let output = RollbackOwnedOutput::new(self.output_path("mp4"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{seek:.3}"))
            .arg("-i")
            .arg(input)
            .arg("-filter_complex")
            .arg(&filter_complex)
            .arg("-map")
            .arg("[vout]");
        if has_audio {
            command.arg("-map").arg("[aout]");
        }
        for arg in video_args {
            command.arg(arg);
        }
        for arg in audio_args {
            command.arg(arg);
        }
        command
            .arg("-video_track_timescale")
            .arg(CLIP_VIDEO_TRACK_TIMESCALE)
            .arg(output.path());
        Self::run_to_completion(command, "clip re-encode").await?;
        let output = output.commit();
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            start = start,
            end = end,
            output = %output.display(),
            "Clip span re-encoded frame-exactly"
        );
        Ok(output)
    }

    /// Convert a video segment to GIF in two passes: the palette is written
    /// to a file, then applied. One graph that splits the frames between
    /// palettegen and paletteuse holds every frame in memory until the
    /// palette is known (measured 2026-11-13: 60 s at 1280 wide and 30 fps
    /// peaked at 6.7 GB; the two passes peaked at 195 MB and wrote the same
    /// bytes).
    pub async fn to_gif(
        &self,
        input: &str,
        start_sec: f32,
        duration_sec: f32,
        width: u32,
        fps: u32,
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        // Rollback-owned and never committed: removed when this call ends.
        let palette = RollbackOwnedOutput::new(self.output_path("png"));
        let output = RollbackOwnedOutput::new(self.output_path("gif"));
        let frames = format!("fps={fps},scale={width}:-1:flags=lanczos");

        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_sec))
            .arg("-t")
            .arg(format!("{:.3}", duration_sec))
            .arg("-i")
            .arg(input)
            .arg("-vf")
            .arg(format!("{frames},palettegen"))
            .arg(palette.path());
        Self::run_to_completion(command, "GIF palette").await?;
        // palettegen exits 0 and writes nothing when no frame reached it:
        // the span is shorter than one frame period at this fps.
        if !palette.path().is_file() {
            return Err(crate::MediaError::NoFrameInRange {
                input: input.to_string(),
                start_sec,
                duration_sec,
                fps,
            });
        }

        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_sec))
            .arg("-t")
            .arg(format!("{:.3}", duration_sec))
            .arg("-i")
            .arg(input)
            .arg("-i")
            .arg(palette.path())
            .arg("-filter_complex")
            .arg(format!("[0:v]{frames}[v];[v][1:v]paletteuse"))
            .arg(output.path());
        Self::run_to_completion(command, "GIF conversion").await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", input = %input, duration = %duration_sec, width = %width, fps = %fps, output = %output.display(), "GIF created");
        Ok(output)
    }

    /// Add text caption overlay to a video with the drawtext filter.
    ///
    /// The caption reaches the filter through a file and is drawn as it is
    /// written (`expansion=none`): it never enters the filter-graph
    /// grammar. Placed inline between quotes, a caption holding `'` closed
    /// the quote and the rest was parsed as filters — a second drawtext
    /// with `textfile=` drew the content of any file the server can read
    /// into the published video; `,` `;` `[` failed the parse.
    pub async fn add_caption(
        &self,
        input: &str,
        text: &str,
        position: &str,
        font_size: u32,
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        let output = RollbackOwnedOutput::new(self.output_path("mp4"));

        // drawtext's y grows downward from the top edge. The first two
        // arms were exchanged: "top" drew at the bottom and the default
        // "bottom" at the top, and any other word drew at the top.
        let y_pos = match position {
            "top" => "10",
            "center" => "(h-text_h)/2",
            "bottom" => "(h-text_h-10)",
            other => {
                return Err(crate::MediaError::FfmpegFailed(format!(
                    "caption position '{other}' is enumerated but has no placement"
                )));
            }
        };

        // Rollback-owned and never committed: removed when this call ends.
        let caption = RollbackOwnedOutput::new(self.output_path("txt"));
        std::fs::write(caption.path(), text)
            .map_err(|e| crate::MediaError::Io(format!("Failed to write caption text: {e}")))?;
        let drawtext = format!(
            "drawtext=textfile={}:expansion=none:fontsize={}:fontcolor=white:box=1:boxcolor=black@0.5:boxborderw=5:x=(w-text_w)/2:y={}",
            filter_option_value(&caption.path().to_string_lossy()),
            font_size,
            y_pos
        );

        let mut command = self.ffmpeg_cmd();
        command
            .arg("-i")
            .arg(input)
            .arg("-vf")
            .arg(&drawtext)
            .arg("-c:a")
            .arg("copy")
            .arg(output.path());
        Self::run_to_completion(command, "caption").await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", input = %input, text = %text, output = %output.display(), "Caption added");
        Ok(output)
    }

    /// Decode an authorized span to 16 kHz mono signed-16 PCM. Resampling and
    /// downmixing happen here, before any speaker-embedding feature extraction.
    pub(crate) async fn decode_speech_pcm_16khz_mono(
        &self,
        input: &std::path::Path,
        start_ms: u64,
        end_ms: u64,
    ) -> Result<Vec<i16>, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        if end_ms <= start_ms {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "PCM span end {end_ms} must be after start {start_ms}"
            )));
        }
        self.ensure_temp_dir()?;
        let output = RollbackOwnedOutput::new(self.output_path("s16le"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-y")
            .arg("-ss")
            .arg(format!("{:.3}", start_ms as f64 / 1_000.0))
            .arg("-to")
            .arg(format!("{:.3}", end_ms as f64 / 1_000.0))
            .arg("-i")
            .arg(input)
            .arg("-vn")
            .arg("-ac")
            .arg("1")
            .arg("-ar")
            .arg("16000")
            .arg("-f")
            .arg("s16le")
            .arg("-acodec")
            .arg("pcm_s16le")
            .arg(output.path());
        Self::run_to_completion(command, "speech-pcm-decode").await?;
        let bytes = std::fs::read(output.path())
            .map_err(|error| crate::MediaError::Io(format!("read decoded PCM span: {error}")))?;
        if bytes.len() % 2 != 0 {
            return Err(crate::MediaError::FfmpegFailed(
                "decoded signed-16 PCM has an odd byte count".to_string(),
            ));
        }
        Ok(bytes
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]]))
            .collect())
    }

    /// Extract the speech track for STT upload (16 kHz mono, 32 kbps mp3
    /// — the profile the provider consumes internally): the long-input
    /// precondition for transcription, after the observed provider body
    /// cap (OpenRouter 413 at >50 MB, 2026-10-25: a 274 MB video container
    /// was uploaded whole). The extraction preserves the source timeline —
    /// word timings map to the original media unchanged.
    pub async fn extract_speech_audio(
        &self,
        input: &std::path::Path,
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        let output = RollbackOwnedOutput::new(self.output_path("mp3"));

        let mut command = self.ffmpeg_cmd();
        command
            .arg("-y")
            .arg("-i")
            .arg(input)
            .arg("-vn")
            .arg("-ac")
            .arg("1")
            .arg("-ar")
            .arg("16000")
            .arg("-b:a")
            .arg("32k")
            .arg(output.path());
        Self::run_to_completion(command, "speech-audio-extract").await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", input = %input.display(), output = %output.display(), "Speech audio extracted for STT upload");
        Ok(output)
    }

    /// Capture audio from the default system input device.
    /// Uses ffmpeg to record from the platform-specific default audio source.
    /// Saves to a WAV file in the temp directory (or specified path).
    pub async fn capture_audio(&self, duration_secs: f32) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        let output = RollbackOwnedOutput::new(self.output_path("wav"));

        // Detect platform-specific audio input device
        let (input_format, input_device) = if cfg!(target_os = "linux") {
            ("alsa", "default")
        } else if cfg!(target_os = "macos") {
            ("avfoundation", ":0")
        } else if cfg!(target_os = "windows") {
            ("dshow", "audio=Microphone")
        } else {
            return Err(crate::MediaError::FfmpegFailed(
                "Unsupported platform for audio capture".to_string(),
            ));
        };

        let mut command = Command::new(&self.ffmpeg_path);
        command
            .arg("-f")
            .arg(input_format)
            .arg("-i")
            .arg(input_device)
            .arg("-t")
            .arg(format!("{:.1}", duration_secs))
            .arg("-ac")
            .arg("1") // mono
            .arg("-ar")
            .arg("16000") // 16kHz sample rate (good for Whisper)
            .arg(output.path());
        let capture_timeout = ffmpeg_timeout().max(Duration::from_secs(
            duration_secs.ceil().max(1.0) as u64 + 60,
        ));
        Self::run_to_completion_with_timeout(command, "audio capture", capture_timeout).await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", duration = %duration_secs, output = %output.display(), "Audio captured");
        Ok(output)
    }

    async fn probe_concat_inputs(&self, video_paths: &[String]) -> Result<f64, crate::MediaError> {
        let mut first: Option<VideoProbeInfo> = None;
        let mut expected_duration = 0.0;
        for path in video_paths {
            let probe = self.probe(path).await?;
            let differs = |reason: String| crate::MediaError::ClipsDiffer {
                clip: path.clone(),
                reason,
            };
            if !probe.has_video_stream {
                return Err(differs("it holds no video stream".to_string()));
            }
            if probe.video_time_base.is_none()
                || (probe.has_audio_stream && probe.audio_time_base.is_none())
            {
                return Err(differs("a track has no valid time base".into()));
            }
            expected_duration += f64::from(probe.duration_secs);
            let Some(first) = &first else {
                first = Some(probe);
                continue;
            };
            if probe.codec != first.codec {
                return Err(differs(format!(
                    "its video codec is {}, the first clip's is {}",
                    probe.codec, first.codec
                )));
            }
            if probe.has_audio_stream != first.has_audio_stream {
                return Err(differs(format!(
                    "it {} audio and the first clip {}",
                    if probe.has_audio_stream {
                        "holds"
                    } else {
                        "holds no"
                    },
                    if first.has_audio_stream {
                        "does"
                    } else {
                        "does not"
                    },
                )));
            }
            if probe.audio_codec != first.audio_codec {
                return Err(differs(format!(
                    "its audio codec is {}, the first clip's is {}",
                    probe.audio_codec, first.audio_codec
                )));
            }
            for (track, current, reference) in [
                ("video", &probe.video_time_base, &first.video_time_base),
                ("audio", &probe.audio_time_base, &first.audio_time_base),
            ] {
                if current != reference {
                    return Err(differs(format!(
                        "its {track} time base is {}, the first clip's is {}",
                        current.as_deref().unwrap_or("absent"),
                        reference.as_deref().unwrap_or("absent")
                    )));
                }
            }
        }
        Ok(expected_duration)
    }

    /// Join compatible clips by stream copy. Every caller, including internal
    /// renders, must agree on codecs, audio presence and track time bases.
    pub async fn concat(&self, video_paths: &[String]) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        if video_paths.len() < 2 {
            return Err(crate::MediaError::FfmpegFailed(
                "At least 2 videos required for concat".to_string(),
            ));
        }
        // Reject control characters that could inject additional ffconcat
        // directives (e.g. newline + `file 'http://...'`).
        for path in video_paths {
            if path.contains('\n') || path.contains('\r') || path.contains('\0') {
                return Err(crate::MediaError::Io(
                    "video concat path contains disallowed newline or control character"
                        .to_string(),
                ));
            }
        }
        let expected_duration = self.probe_concat_inputs(video_paths).await?;
        self.ensure_temp_dir()?;

        let output = RollbackOwnedOutput::new(self.output_path("mp4"));

        // Write concat list — absolutize relative paths because FFmpeg resolves
        // relative entries in a concat list against the list file's directory (`temp_dir`).
        let cwd = std::env::current_dir().map_err(|e| {
            crate::MediaError::FfmpegFailed(format!("Failed to resolve current directory: {e}"))
        })?;
        let list_path = RollbackOwnedOutput::new(self.output_path("txt"));
        let list_content: String = video_paths
            .iter()
            .map(|p| {
                let path = std::path::Path::new(p);
                let resolved = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    cwd.join(path)
                };
                let s = resolved.to_string_lossy();
                format!("file '{}'", s.replace('\'', "'\\''"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.concat_via_list(&list_path, &list_content, &output, "concat")
            .await?;
        let measured = self.probe(&output.path().to_string_lossy()).await?;
        // Allow frame/packet rounding without hiding substantial timeline drift.
        let tolerance = (video_paths.len() as f64 * 0.05).min(0.5);
        if !measured.has_video_stream
            || (f64::from(measured.duration_secs) - expected_duration).abs() > tolerance
        {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "Expected a {expected_duration:.3}s video join; output has video={} and duration {:.3}s",
                measured.has_video_stream, measured.duration_secs,
            )));
        }
        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", clip_count = video_paths.len(), output = %output.display(), "Videos concatenated");
        Ok(output)
    }

    /// Enumerate the video stream's keyframe PTS seconds, ascending — the
    /// stream-copy boundary anchor for the redaction segment plan. A
    /// stream-copy read starts at the previous keyframe (empirical ffmpeg
    /// 8.0.1, 2026-10-29: `-ss 2.5 -to 3.5 -c copy` on a 1s-GOP source yields
    /// the 1.5s `[2.0, 3.5]`), so every copy-segment boundary must be a
    /// keyframe for the rendered timeline to tile the source exactly.
    pub async fn video_keyframe_times(&self, input: &str) -> Result<Vec<f64>, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        let mut command = Self::ffprobe_cmd();
        command
            .arg("-v")
            .arg("error")
            .arg("-select_streams")
            .arg("v:0")
            .arg("-skip_frame")
            .arg("nokey")
            .arg("-show_entries")
            .arg("frame=pts_time")
            .arg("-of")
            .arg("csv=p=0")
            .arg("-i")
            .arg(input);
        let output = Self::run_ffprobe_bounded(command, "keyframe scan")
            .await
            .map_err(|e| match e {
                crate::MediaError::Io(message) => crate::MediaError::FfmpegFailed(message),
                other => other,
            })?;
        if !output.status.success() {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "ffprobe keyframe scan failed with status {}: {}",
                output.status,
                failure_text(&output.stderr)
            )));
        }
        let mut times = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| line.trim().parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.0)
            .collect::<Vec<f64>>();
        times.sort_by(f64::total_cmp);
        times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        Ok(times)
    }

    /// Render one re-encoded segment of a redaction render: clip
    /// `[start_sec, end_sec]` from `input` applying the `filter_complex`
    /// graph (built for the segment's local timeline — input `-ss` shifts `t`
    /// to 0, verified empirically: `enable='between(t,…)'` windows are exact
    /// to the frame). Video re-encodes with the caller-supplied encoder
    /// arguments (the render keeps one codec family per output so the
    /// concat demuxer's uniform-stream contract holds); audio stream-copies
    /// (`-map 0:a?` — sources without audio copy nothing).
    pub async fn clip_filtered(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
        filter_complex: &str,
        video_encoder_args: &[&str],
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        let output = RollbackOwnedOutput::new(self.output_path("mp4"));
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_sec))
            .arg("-to")
            .arg(format!("{:.3}", end_sec))
            .arg("-i")
            .arg(input)
            .arg("-filter_complex")
            .arg(filter_complex)
            .arg("-map")
            .arg("[vout]")
            .arg("-map")
            .arg("0:a?")
            .arg("-c:a")
            .arg("copy");
        if video_encoder_args.is_empty() {
            return Err(crate::MediaError::FfmpegFailed(
                "filtered clip requires explicit video encoder arguments".to_string(),
            ));
        }
        for arg in video_encoder_args {
            command.arg(arg);
        }
        command
            .arg("-video_track_timescale")
            .arg(CLIP_VIDEO_TRACK_TIMESCALE)
            .arg(output.path());
        Self::run_to_completion(command, "redact filtered clip").await?;

        let output = output.commit();
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            start = start_sec,
            end = end_sec,
            output = %output.display(),
            "Redaction segment re-encoded"
        );
        Ok(output)
    }

    /// Split `input` into consecutive stream-copied parts at the given
    /// keyframe-aligned boundary times (one part per boundary, plus the
    /// trailing part), using the segment muxer — the lossless, seek-free
    /// split whose parts tile the source exactly.
    ///
    /// A `-ss`/`-to` stream copy cannot do this: its video read overshoots
    /// by the frame-reorder depth on B-frame sources (empirically pinned
    /// 2026-10-29: a `-to 1.0` copy on an H.264 source yields 12 frames,
    /// not 10) and its audio seek lands whole frames off, which would
    /// duplicate redacted-range frames and drift the concatenated timeline.
    /// The muxer reads linearly from zero and cuts at the first keyframe at
    /// or after each boundary — each boundary is lowered by 1 ms so float
    /// drift between ffprobe's and the muxer's keyframe timestamps can only
    /// select the intended keyframe, never the next one. Returns the part
    /// paths in time order.
    pub async fn segment_split(
        &self,
        input: &str,
        boundaries: &[f64],
    ) -> Result<Vec<PathBuf>, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        self.ensure_temp_dir()?;

        // A unique scratch directory per call: the muxer writes numbered
        // parts there; each is promoted into the runner's temp root.
        let scratch = self.temp_dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&scratch).map_err(|error| {
            crate::MediaError::Io(format!(
                "Failed to create segment-split scratch directory {}: {error}",
                scratch.display()
            ))
        })?;
        // Held across the ffmpeg await: cancellation or an early error must
        // not leave the scratch directory behind.
        let scratch_guard = crate::tools::processing::TempPathGuard::dir(scratch.clone());
        let pattern = scratch.join("part_%03d.mp4");
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-y")
            .arg("-i")
            .arg(input)
            .arg("-c")
            .arg("copy")
            .arg("-f")
            .arg("segment")
            .arg("-reset_timestamps")
            .arg("1")
            .arg("-segment_format_options")
            .arg(format!(
                "video_track_timescale={CLIP_VIDEO_TRACK_TIMESCALE}"
            ));
        if !boundaries.is_empty() {
            let times = boundaries
                .iter()
                .map(|t| format!("{:.3}", (t - 0.001).max(0.0)))
                .collect::<Vec<_>>()
                .join(",");
            command.arg("-segment_times").arg(times);
        }
        command.arg(&pattern);
        let run = Self::run_to_completion(command, "segment split").await;
        if let Err(error) = run {
            return Err(error);
        }

        let mut parts: Vec<PathBuf> = Vec::new();
        for index in 0u32.. {
            let part = scratch.join(format!("part_{index:03}.mp4"));
            if !part.is_file() {
                break;
            }
            let output = RollbackOwnedOutput::new(self.output_path("mp4"));
            if let Err(error) = std::fs::rename(&part, output.path()) {
                for promoted in &parts {
                    discard_clip_intermediate(promoted);
                }
                return Err(crate::MediaError::Io(format!(
                    "Failed to promote split part {}: {error}",
                    part.display()
                )));
            }
            parts.push(output.commit());
        }
        // The parts are promoted; the scratch directory is no longer
        // needed. Drop the guard to remove it now (and on every earlier
        // return path).
        drop(scratch_guard);
        if parts.is_empty() {
            return Err(crate::MediaError::FfmpegFailed(
                "segment split produced no parts".to_string(),
            ));
        }
        tracing::info!(
            target: "hkask.mcp.media.ffmpeg",
            input = %input,
            boundaries = boundaries.len(),
            parts = parts.len(),
            "Media split into stream-copied parts"
        );
        Ok(parts)
    }

    /// Sample original decoded frames at least `interval_sec` apart.
    /// `showinfo` runs after selection and before encoding: its PTS belongs to
    /// the source frame, not an fps filter's synthetic output timeline.
    pub(crate) async fn extract_keyframes(
        &self,
        input: &str,
        interval_sec: f32,
        max_frames: u32,
    ) -> Result<ExtractedFrames, crate::MediaError> {
        self.extract_keyframes_with_timeout(input, interval_sec, max_frames, ffmpeg_timeout())
            .await
    }

    async fn extract_keyframes_with_timeout(
        &self,
        input: &str,
        interval_sec: f32,
        max_frames: u32,
        timeout: Duration,
    ) -> Result<ExtractedFrames, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        if !interval_sec.is_finite() || interval_sec <= 0.0 || max_frames == 0 {
            return Err(crate::MediaError::FfmpegFailed(
                "Invalid frame sampling controls".into(),
            ));
        }
        self.ensure_temp_dir()?;

        let directory = self.temp_dir.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&directory).map_err(|error| {
            crate::MediaError::Io(format!(
                "Failed to create keyframe scratch directory {}: {error}",
                directory.display()
            ))
        })?;
        let mut frames = ExtractedFrames {
            directory,
            paths: Vec::new(),
            timestamps_sec: Vec::new(),
        };
        let pattern = frames.directory.join("frame_%03d.jpg");

        let mut command = self.ffmpeg_cmd();
        command
            .arg("-copyts")
            .arg("-i")
            .arg(input)
            .arg("-map").arg("0:v:0")
            .arg("-vf")
            .arg(format!("select='isnan(prev_selected_t)+gte(t-prev_selected_t,{interval_sec})',showinfo,scale=640:-1"))
            .arg("-fps_mode").arg("vfr")
            .arg("-frames:v")
            .arg(max_frames.to_string())
            .arg(&pattern);
        let output = Self::run_output_with_timeout(command, "frame extraction", timeout).await?;
        if !output.status.success() {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "frame extraction failed: {}",
                failure_text(&output.stderr)
            )));
        }
        let timestamps = selected_frame_timestamps(&String::from_utf8_lossy(&output.stderr))?;

        for entry in std::fs::read_dir(&frames.directory).map_err(|error| {
            crate::MediaError::Io(format!(
                "Failed to read keyframe scratch directory {}: {error}",
                frames.directory.display()
            ))
        })? {
            let path = entry
                .map_err(|error| {
                    crate::MediaError::Io(format!("Failed to read extracted frame entry: {error}"))
                })?
                .path();
            if path.extension().and_then(|extension| extension.to_str()) == Some("jpg") {
                frames.paths.push(path);
            }
        }
        frames.paths.sort();
        if frames.paths.len() > max_frames as usize {
            return Err(crate::MediaError::FfmpegFailed(
                "Frame output exceeded requested maximum".into(),
            ));
        }
        // FFmpeg can filter one extra frame before the encoder's frame limit
        // stops it. Match only encoded files, and refuse missing observations.
        if timestamps.len() < frames.paths.len() {
            return Err(crate::MediaError::FfmpegFailed(format!(
                "Missing source PTS: {} images, {} observations",
                frames.paths.len(),
                timestamps.len()
            )));
        }
        frames.timestamps_sec = timestamps.into_iter().take(frames.paths.len()).collect();

        tracing::info!(target: "hkask.mcp.media.ffmpeg", input = %input, frame_count = frames.len(), "Keyframes extracted");
        Ok(frames)
    }

    /// Trim an audio file, or the audio of a video, to start/end seconds as
    /// a PCM WAV cut on the sample.
    pub async fn audio_trim(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
    ) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        let probe = match self.probe(input).await {
            Err(error @ crate::MediaError::NotMedia { .. }) => return Err(error),
            probe => probe.ok(),
        };
        self.audio_trim_probed(input, start_sec, end_sec, probe.as_ref())
            .await
    }

    /// [`FfmpegRunner::audio_trim`] for a caller that has already probed
    /// the input.
    async fn audio_trim_probed(
        &self,
        input: &str,
        start_sec: f32,
        end_sec: f32,
        probe: Option<&VideoProbeInfo>,
    ) -> Result<PathBuf, crate::MediaError> {
        // The output is published as WAV, so its payload must be PCM. The
        // stream copy this replaced wrapped mp3/aac in a RIFF header that
        // players and STT uploads refuse, and cut PCM at packet boundaries
        // (a 1.0 s request returned 1.024 s). Decoding cuts on the sample; a
        // PCM source is re-written in its own sample format, which keeps the
        // samples bit-identical. A failed probe falls back to 16-bit PCM.
        if let Some(probe) = probe
            && start_sec >= probe.duration_secs
        {
            return Err(crate::MediaError::RangeOutsideMedia {
                input: input.to_string(),
                start_sec,
                duration_secs: probe.duration_secs,
            });
        }
        let codec = wav_pcm_codec(probe.map(|probe| probe.audio_codec.as_str()));
        self.ensure_temp_dir()?;
        let output = RollbackOwnedOutput::new(self.output_path("wav"));
        let duration = end_sec - start_sec;
        let mut command = self.ffmpeg_cmd();
        command
            .arg("-ss")
            .arg(format!("{:.3}", start_sec))
            .arg("-t")
            .arg(format!("{:.3}", duration))
            .arg("-i")
            .arg(input)
            .arg("-vn")
            .arg("-c:a")
            .arg(codec)
            .arg(output.path());
        Self::run_to_completion(command, "audio trim").await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", input = %input, duration = %duration, output = %output.display(), "Audio trimmed");
        Ok(output)
    }

    /// Concatenate audio files into one PCM WAV, in order.
    ///
    /// Every input is decoded and joined through the concat filter, which
    /// resamples to the first input's rate and layout. The output keeps the
    /// sample format the inputs share when all are the same PCM format (a
    /// reel cut from a 24-bit recording stays 24-bit); anything else, or a
    /// mix, is written as 16-bit. The concat demuxer
    /// with stream copy this replaced appended each input's raw packets
    /// under the first input's header: an mp3 after a wav became noise, a
    /// 48 kHz file after a 16 kHz one played at a third of its speed, and
    /// a single input was copied verbatim under a `.wav` name.
    pub async fn audio_concat(&self, audio_paths: &[String]) -> Result<PathBuf, crate::MediaError> {
        if !self.available {
            return Err(crate::MediaError::FfmpegUnavailable);
        }
        if audio_paths.is_empty() {
            return Err(crate::MediaError::Io(
                "audio_concat requires at least one file".to_string(),
            ));
        }
        // One codec for the whole join: the inputs' own when they agree. A
        // failed probe, a compressed input or a mix resolves to 16-bit.
        let mut codec: Option<&'static str> = None;
        for path in audio_paths {
            let probe = self.probe(path).await.ok();
            let this = wav_pcm_codec(probe.as_ref().map(|probe| probe.audio_codec.as_str()));
            codec = match codec {
                None => Some(this),
                Some(shared) if shared == this => Some(shared),
                Some(_) => Some("pcm_s16le"),
            };
        }
        let codec = codec.unwrap_or("pcm_s16le");
        self.ensure_temp_dir()?;
        let output = RollbackOwnedOutput::new(self.output_path("wav"));
        let mut command = self.ffmpeg_cmd();
        let mut graph = String::new();
        for (index, path) in audio_paths.iter().enumerate() {
            command.arg("-i").arg(path);
            graph.push_str(&format!("[{index}:a:0]"));
        }
        graph.push_str(&format!("concat=n={}:v=0:a=1[out]", audio_paths.len()));
        command
            .arg("-filter_complex")
            .arg(graph)
            .arg("-map")
            .arg("[out]")
            .arg("-c:a")
            .arg(codec)
            .arg(output.path());
        Self::run_to_completion(command, "audio concat").await?;

        let output = output.commit();
        tracing::info!(target: "hkask.mcp.media.ffmpeg", clip_count = audio_paths.len(), output = %output.display(), "Audio concatenated");
        Ok(output)
    }
}

#[cfg(test)]
mod tests;
