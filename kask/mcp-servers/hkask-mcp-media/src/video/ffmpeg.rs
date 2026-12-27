//! ffmpeg subprocess wrappers for video processing.
//!
//! Detects ffmpeg at startup with graceful degradation.
//! All operations use temp directories for output files.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Wall-clock ceiling for one ffmpeg invocation. A wedged encoder must not
/// hold a heavy-operation slot forever; `kill_on_drop` only helps when the
/// caller future is dropped, not when the child itself stops making progress.
const DEFAULT_FFMPEG_TIMEOUT_SECS: u64 = 1800;
/// Wall-clock ceiling for one ffprobe invocation (metadata/keyframe scans).
const DEFAULT_FFPROBE_TIMEOUT_SECS: u64 = 60;
/// Upper bound on ranges in one EDL filter graph. Each range contributes a
/// trim/atrim/pad chain, so an unbounded plan would eventually exceed the
/// OS's per-argument limit before ffmpeg could run.
const MAX_TIME_PLAN_RANGES: usize = 256;

fn env_timeout_secs(name: &str, default_secs: u64) -> u64 {
    match std::env::var(name) {
        Ok(raw) if !raw.is_empty() => match raw.parse::<u64>() {
            Ok(0) => {
                tracing::warn!(
                    target: "hkask.mcp.media.ffmpeg",
                    env_var = name,
                    raw = %raw,
                    "timeout env var is 0 — using default {default_secs}s"
                );
                default_secs
            }
            Ok(secs) => secs,
            Err(_) => {
                tracing::warn!(
                    target: "hkask.mcp.media.ffmpeg",
                    env_var = name,
                    raw = %raw,
                    "timeout env var is not a valid u64 — using default {default_secs}s"
                );
                default_secs
            }
        },
        _ => default_secs,
    }
}

fn ffmpeg_timeout() -> Duration {
    Duration::from_secs(env_timeout_secs(
        "HKASK_MEDIA_FFMPEG_TIMEOUT_SECS",
        DEFAULT_FFMPEG_TIMEOUT_SECS,
    ))
}

fn ffprobe_timeout() -> Duration {
    Duration::from_secs(env_timeout_secs(
        "HKASK_MEDIA_FFPROBE_TIMEOUT_SECS",
        DEFAULT_FFPROBE_TIMEOUT_SECS,
    ))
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
mod tests {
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
            selected_frame_timestamps(
                "[Parsed_showinfo_1] pts_time:2\n[Parsed_showinfo_1] pts_time:1"
            )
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

        let assert_rolled_back =
            |error: crate::MediaError| -> Result<(), Box<dyn std::error::Error>> {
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
}
