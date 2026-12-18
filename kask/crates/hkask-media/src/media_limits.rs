//! Shared resource limits for media MCP operations.
//!
//! These caps are admission limits: callers must reject zero or over-cap
//! requests where the operation requires at least one item. They must never
//! clamp or silently truncate requested work.

/// Maximum number of audio or video inputs accepted by concat operations.
pub const MAX_CONCAT_ITEMS: usize = 64;
/// Maximum number of keyframes accepted by one extraction request.
pub const MAX_EXTRACTED_FRAMES: u32 = 256;
/// Default number of research jobs returned by `job_list`.
pub const DEFAULT_JOB_LIST_LIMIT: usize = 20;
/// Maximum number of research jobs returned by `job_list`.
pub const MAX_JOB_LIST_LIMIT: usize = 256;
/// Maximum duration in seconds accepted by microphone capture
/// (`audio_capture`, `record_and_transcribe`). One hour. `f32` to match
/// the request fields it caps.
pub const MAX_CAPTURE_DURATION_SECS: f32 = 3600.0;
/// Default page size returned by `layers_transcript`.
pub const DEFAULT_LAYERS_TRANSCRIPT_LIMIT: u32 = 200;
/// Maximum page size accepted by `layers_transcript` (admission cap).
pub const MAX_LAYERS_TRANSCRIPT_LIMIT: u32 = 1000;
/// Default maximum stream height (720p) for platform video resolution.
///
/// The media/nostr panels read `kask.media.stream_max_height` and pass it to
/// the widget's yt-dlp format selector; this is the shared default.
pub const DEFAULT_STREAM_MAX_HEIGHT: u32 = 720;
/// Default retention for the media server's reading-image cache, in days.
///
/// `0` disables age-based eviction; the cache is then bounded only by
/// explicit cleanup. Shared by the settings layer and the media server so
/// the default cannot drift between the GPUI and the child process.
pub const DEFAULT_CACHE_DAYS: u32 = 30;
/// Maximum encoded image bytes accepted by the vision loader.
pub const MAX_VISION_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Maximum source video dimension accepted before scaler/frame allocation.
pub const MAX_VIDEO_FRAME_DIMENSION: u32 = 8192;

/// Wall-clock budget for one yt-dlp resolution or version probe.
pub const YT_DLP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// Maximum stdout or stderr bytes retained from one yt-dlp invocation.
pub const YT_DLP_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
