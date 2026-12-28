//! URL resolution for streaming video playback.
//!
//! The media widget's `VideoPlayer` opens local files via FFmpeg. For remote
//! URLs, FFmpeg can stream directly over http/https — but only if the URL
//! points to a media file (mp4, webm, etc.). URLs from video platforms
//! (YouTube, Vimeo, etc.) serve HTML pages, not media streams, so they need
//! to be resolved to a direct stream URL first.
//!
//! `resolve_stream_url` handles this: if the URL looks like a direct media
//! file, it passes through unchanged. Otherwise it shells out to `yt-dlp -g`
//! to resolve the stream URL. yt-dlp supports 1000+ sites, so this is not
//! YouTube-specific — any URL yt-dlp can handle will work.
//!
//! The yt-dlp binary is resolved once per call by probing PATH plus common
//! install locations. Candidate order, version parsing, equal-version priority,
//! and stderr classification come from `hkask_media::ytdlp`; only runtime-specific
//! subprocess execution remains local to the widget.
//!
//! The format selector prefers a best-video + best-audio pair capped at the
//! configured height (720p by default), then falls back to a progressive
//! stream. DASH pairs are returned separately so the playback worker can
//! open both inputs.

use futures::io::{AsyncRead, AsyncReadExt};
use http_client::{AsyncBody, HttpClient, HttpRequestExt as _, RedirectPolicy, Request};
use smol::future::FutureExt;
use smol::process::{Command, Stdio};
use std::net::ToSocketAddrs as _;
use std::sync::Arc;
use std::time::Duration;

/// File extensions that FFmpeg can stream directly over http/https.
/// If a URL ends with one of these, no yt-dlp resolution is needed.
const DIRECT_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "webm", "mkv", "avi", "mov", "flv", "wmv", "m4v", "mpg", "mpeg", "ts", "ogv", "3gp",
];

/// HLS/DASH manifests are containers of further URLs. FFmpeg resolves those
/// segment URIs itself, so validating the manifest URL alone cannot keep
/// playback inside the SSRF perimeter.
fn is_streaming_manifest(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or(url);
    let path = path.split('#').next().unwrap_or(path);
    let Some(filename) = path.rsplit('/').next() else {
        return false;
    };
    let Some(dot_pos) = filename.rfind('.') else {
        return false;
    };
    matches!(
        filename[dot_pos + 1..].to_ascii_lowercase().as_str(),
        "m3u8" | "mpd"
    )
}

/// The resolved streaming URLs for a video: the video URL plus, when the
/// source serves split DASH streams (modern YouTube), a separate audio-only
/// URL. `None` means the video URL already carries audio (progressive
/// format or direct file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamUrls {
    pub video: String,
    pub audio: Option<String>,
    pub warning: Option<String>,
}

/// The typed resolution failure for a streaming URL — why a video URL
/// could not be turned into a streamable one (the hkask-* string-error
/// standard: typed errors, not `Result<_, String>`).
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    /// The URL failed the shared media-URL safety validation (scheme,
    /// credentials, host, SSRF guard) — the typed MediaUrlError carries
    /// the rejection reason.
    #[error("unsafe media URL: {0}")]
    UnsafeUrl(#[source] crate::media_ref::MediaUrlError),
    /// The URL parsed but carries no host.
    #[error("unsafe media URL: missing host")]
    MissingHost,
    /// The URL's port could not be determined.
    #[error("unsafe media URL: unknown port")]
    UnknownPort,
    /// DNS resolution of the URL's host failed.
    #[error("media URL DNS resolution failed: {0}")]
    Dns(#[source] std::io::Error),
    /// No yt-dlp binary was found on PATH or the common install locations.
    #[error(
        "yt-dlp not found on PATH or common install locations — install it to stream from video platforms (YouTube, Vimeo, etc.)"
    )]
    YtDlpNotFound,
    /// The yt-dlp subprocess could not be launched.
    #[error("failed to run yt-dlp: {0}")]
    YtDlpSpawn(#[source] std::io::Error),
    /// Reading the child's pipes failed.
    #[error("failed to read yt-dlp output: {0}")]
    YtDlpIo(#[source] std::io::Error),
    /// The child exceeded its wall-clock budget and was killed.
    #[error("yt-dlp exceeded its {0:?} execution budget")]
    YtDlpTimeout(Duration),
    /// The child exceeded the retained stdout/stderr byte budget.
    #[error("yt-dlp output exceeded the {limit}-byte limit")]
    YtDlpOutputLimit { limit: usize },
    /// yt-dlp ran and failed; the classified issue carries the actionable
    /// message (the same classification the warning path uses).
    #[error("{}", .0.actionable_message())]
    YtDlp(hkask_media::ytdlp::YtDlpIssue),
    /// yt-dlp exited successfully but printed no stream URL.
    #[error("yt-dlp produced no output URL")]
    NoOutputUrl,
    /// A direct HLS/DASH manifest was supplied. FFmpeg would fetch the
    /// manifest's segment URIs itself, bypassing the SSRF guard that
    /// validated only the top-level URL.
    #[error(
        "HLS/DASH manifests are not streamed directly because their segment URLs cannot be validated"
    )]
    ManifestNotStreamable,
    /// The redirect probe's HTTP request could not be built or sent.
    #[error("media URL request failed: {0}")]
    Request(String),
    /// The redirect probe reached the server but it refused the request.
    #[error("media URL returned HTTP {0}")]
    HttpStatus(u16),
    /// A redirect response carried no usable `Location` header.
    #[error("media URL redirect had no usable Location header")]
    MissingRedirectLocation,
    /// The redirect chain exceeded the bounded hop count.
    #[error("media URL redirected more than {0} times")]
    TooManyRedirects(usize),
}

/// Default maximum stream height (720p) for platform video resolution.
pub use hkask_media::media_limits::DEFAULT_STREAM_MAX_HEIGHT;

/// Redirect hops followed before a direct media URL is handed to FFmpeg.
const MAX_MEDIA_REDIRECTS: usize = 5;
/// Bound on one redirect-probe request.
const REDIRECT_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Build the yt-dlp format selector for a maximum stream height.
///
/// The selector prefers a merged best-video+best-audio pair capped at
/// `max_height`, then falls back to a progressive stream. `0` is treated as
/// `1` so a malformed setting cannot produce an invalid selector.
#[must_use]
pub fn format_selector(max_height: u32) -> String {
    let height = max_height.max(1);
    format!("bv*[height<={height}]+ba/b[height<={height}]/b")
}

/// Resolve a video URL to streamable URL(s) with a maximum stream height.
///
/// - If the URL has a direct video file extension → returned as-is (FFmpeg
///   streams it natively via its http/https protocol handler).
/// - Otherwise → `yt-dlp -g` resolves the direct stream URL(s). This handles
///   YouTube, Vimeo, Twitch, Dailymotion, Bilibili, and 1000+ other sites
///   that yt-dlp supports.
/// - For DASH-only sources (most modern YouTube), yt-dlp prints TWO URLs —
///   video-only then audio-only — and the player must open both; a single
///   video-only URL would play silent video.
/// - If yt-dlp is not installed or fails → the resolution error is returned;
///   platform HTML must not be mislabeled as a direct media stream.
pub async fn resolve_stream_urls_with_height(
    url: &str,
    max_height: u32,
    executor: &gpui::BackgroundExecutor,
) -> Result<StreamUrls, StreamError> {
    let canonical = canonical_network_url(url)?;
    validate_network_url(&canonical).await?;
    if is_streaming_manifest(&canonical) {
        return Err(StreamError::ManifestNotStreamable);
    }
    if is_direct_video_url(&canonical) {
        return Ok(StreamUrls {
            video: canonical,
            audio: None,
            warning: None,
        });
    }

    let resolved = resolve_with_yt_dlp(&canonical, max_height, executor).await?;
    let video = canonical_network_url(&resolved.video)?;
    validate_network_url(&video).await?;
    if is_streaming_manifest(&video) {
        return Err(StreamError::ManifestNotStreamable);
    }
    let audio = resolved
        .audio
        .as_deref()
        .map(canonical_network_url)
        .transpose()?;
    if let Some(audio) = audio.as_deref() {
        validate_network_url(audio).await?;
        if is_streaming_manifest(audio) {
            return Err(StreamError::ManifestNotStreamable);
        }
    }
    Ok(StreamUrls {
        video,
        audio,
        warning: resolved.warning,
    })
}

/// Canonicalize an HTTP(S) URL with the same parser the SSRF guard uses.
///
/// Callers must hand this canonical string to subprocesses and HTTP clients,
/// not the raw caller spelling: `url::Url` and tools such as yt-dlp/FFmpeg can
/// disagree on backslashes and userinfo, which is a parser-differential SSRF.
pub(crate) fn canonical_network_url(url: &str) -> Result<String, StreamError> {
    crate::media_ref::validate_remote_url_with_addresses(url, &[])
        .map(|parsed| parsed.to_string())
        .map_err(StreamError::UnsafeUrl)
}

pub(crate) async fn validate_network_url(url: &str) -> Result<(), StreamError> {
    let parsed = crate::media_ref::validate_remote_url_with_addresses(url, &[])
        .map_err(StreamError::UnsafeUrl)?;
    let host = parsed
        .host_str()
        .ok_or(StreamError::MissingHost)?
        .to_string();
    let port = parsed
        .port_or_known_default()
        .ok_or(StreamError::UnknownPort)?;
    let addresses = smol::unblock(move || {
        (host.as_str(), port)
            .to_socket_addrs()
            .map(|addresses| addresses.map(|address| address.ip()).collect::<Vec<_>>())
    })
    .await
    .map_err(StreamError::Dns)?;
    crate::media_ref::validate_remote_url_with_addresses(url, &addresses)
        .map(|_| ())
        .map_err(StreamError::UnsafeUrl)
}

/// Resolve the redirect chain of direct stream URLs before FFmpeg opens them.
///
/// FFmpeg is opened with `max_redirects=0` (the SSRF guard in
/// `video_decoder::ffmpeg_impl::open_input`), so a public media URL that
/// legitimately redirects to a CDN — Blossom servers do exactly this —
/// fails with `EIO` unless the final URL is resolved first. Every hop is
/// canonicalized and validated with the same policy as the original URL,
/// and the probe uses `GET` because some servers answer `HEAD` differently
/// (Blossom returns 200 to `HEAD` and 302 to `GET`). Platform URLs that
/// yt-dlp resolved to a different host are left untouched.
pub(crate) async fn resolve_stream_redirects(
    client: &Arc<dyn HttpClient>,
    original_url: &str,
    urls: StreamUrls,
) -> Result<StreamUrls, StreamError> {
    let original = canonical_network_url(original_url)?;
    let StreamUrls {
        video,
        audio,
        mut warning,
    } = urls;
    let video = if should_resolve_redirects(&original, &video) {
        match resolve_redirects(client, &video).await {
            Ok(resolved) => resolved,
            Err(error) if probe_failure_is_recoverable(&error) => {
                append_warning(
                    &mut warning,
                    format!("redirect probe failed ({error}); trying the original URL"),
                );
                video
            }
            Err(error) => return Err(error),
        }
    } else {
        video
    };
    let audio = match audio {
        Some(audio) if should_resolve_redirects(&original, &audio) => {
            match resolve_redirects(client, &audio).await {
                Ok(resolved) => Some(resolved),
                Err(error) if probe_failure_is_recoverable(&error) => {
                    append_warning(
                        &mut warning,
                        format!("audio redirect probe failed ({error}); trying the original URL"),
                    );
                    Some(audio)
                }
                Err(error) => return Err(error),
            }
        }
        other => other,
    };
    Ok(StreamUrls {
        video,
        audio,
        warning,
    })
}

/// A probe that could not reach or read the server must not take away a URL
/// FFmpeg might still open directly. Redirect-policy and manifest refusals
/// stay fail-closed: they name a boundary the player must not cross.
fn probe_failure_is_recoverable(error: &StreamError) -> bool {
    match error {
        StreamError::Request(_) => true,
        StreamError::HttpStatus(status) => matches!(*status, 401 | 403 | 405 | 406 | 416),
        _ => false,
    }
}

fn append_warning(warning: &mut Option<String>, note: String) {
    *warning = Some(match warning.take() {
        Some(existing) => format!("{existing}; {note}"),
        None => note,
    });
}

/// A direct media URL (by extension) or a yt-dlp passthrough of the caller's
/// own URL can be a CDN redirect; a platform URL yt-dlp resolved to a
/// different host is left to the player, which already refuses redirects.
fn should_resolve_redirects(original: &str, resolved: &str) -> bool {
    is_direct_video_url(resolved) || resolved == original
}

async fn resolve_redirects(client: &Arc<dyn HttpClient>, url: &str) -> Result<String, StreamError> {
    let mut current = canonical_network_url(url)?;
    for _ in 0..=MAX_MEDIA_REDIRECTS {
        validate_network_url(&current).await?;
        let (mut status, mut location) = probe_redirect(client, &current, true).await?;
        if status == http_client::StatusCode::FORBIDDEN
            || status == http_client::StatusCode::RANGE_NOT_SATISFIABLE
        {
            // Some servers reject a ranged probe but serve the same URL
            // normally; retry once without the Range header.
            (status, location) = probe_redirect(client, &current, false).await?;
        }
        if status.is_redirection() {
            let location = location.ok_or(StreamError::MissingRedirectLocation)?;
            let base = url::Url::parse(&current)
                .map_err(|error| StreamError::Request(format!("invalid media URL: {error}")))?;
            let next = base.join(&location).map_err(|error| {
                StreamError::Request(format!("invalid redirect target {location:?}: {error}"))
            })?;
            current = canonical_network_url(next.as_str())?;
            continue;
        }
        if status.is_success() {
            if is_streaming_manifest(&current) {
                return Err(StreamError::ManifestNotStreamable);
            }
            return Ok(current);
        }
        return Err(StreamError::HttpStatus(status.as_u16()));
    }
    Err(StreamError::TooManyRedirects(MAX_MEDIA_REDIRECTS))
}

async fn probe_redirect(
    client: &Arc<dyn HttpClient>,
    url: &str,
    range: bool,
) -> Result<(http_client::StatusCode, Option<String>), StreamError> {
    let mut request = Request::get(url)
        .follow_redirects(RedirectPolicy::NoFollow)
        .timeout(REDIRECT_PROBE_TIMEOUT);
    if range {
        request = request.header("Range", "bytes=0-0");
    }
    let request = request
        .body(AsyncBody::default())
        .map_err(|error| StreamError::Request(format!("invalid media request: {error}")))?;
    let response = client
        .send(request)
        .await
        .map_err(|error| StreamError::Request(error.to_string()))?;
    let status = response.status();
    let location = response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    Ok((status, location))
}

/// Check whether a URL points directly to a video file (has a known video
/// extension before any query string). If true, FFmpeg can stream it
/// directly without yt-dlp.
fn is_direct_video_url(url: &str) -> bool {
    // Strip query string and fragment.
    let path = url.split('?').next().unwrap_or(url);
    let path = path.split('#').next().unwrap_or(path);

    let Some(filename) = path.rsplit('/').next() else {
        return false;
    };
    let Some(dot_pos) = filename.rfind('.') else {
        return false;
    };
    let extension = filename[dot_pos + 1..].to_ascii_lowercase();
    DIRECT_VIDEO_EXTENSIONS.contains(&extension.as_str())
}

/// Probe candidates in shared priority order and return the newest valid version.
async fn newest_yt_dlp_binary(executor: &gpui::BackgroundExecutor) -> Option<String> {
    let candidates = hkask_media::ytdlp::candidate_paths();

    let mut best: Option<(String, Vec<u64>)> = None;
    for candidate in candidates {
        let mut command = Command::new(&candidate);
        command.arg("--version");
        let output = match run_bounded_command(
            command,
            hkask_media::media_limits::YT_DLP_TIMEOUT,
            hkask_media::media_limits::YT_DLP_MAX_OUTPUT_BYTES,
            executor,
        )
        .await
        {
            Ok(output) => output,
            Err(StreamError::YtDlpSpawn(io)) if io.kind() == std::io::ErrorKind::NotFound => {
                log::debug!("hkask-media-widget: yt-dlp candidate {candidate} is absent");
                continue;
            }
            Err(error) => {
                log::warn!("hkask-media-widget: yt-dlp candidate {candidate} failed: {error}");
                continue;
            }
        };
        if !output.status.success() {
            continue;
        }
        let version_text = String::from_utf8_lossy(&output.stdout).to_string();
        let Some(version) = hkask_media::ytdlp::parse_version(&version_text) else {
            continue;
        };
        let is_newer = best
            .as_ref()
            .map(|(_, current)| hkask_media::ytdlp::candidate_is_preferred(&version, current))
            .unwrap_or(true);
        if is_newer {
            best = Some((candidate, version));
        }
    }
    best.map(|(path, _)| path)
}

struct BoundedProcessOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

async fn read_capped<R: AsyncRead + Unpin>(
    reader: Option<R>,
    limit: usize,
) -> Result<Vec<u8>, StreamError> {
    let mut bytes = Vec::new();
    if let Some(reader) = reader {
        let read_limit = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
        reader
            .take(read_limit)
            .read_to_end(&mut bytes)
            .await
            .map_err(StreamError::YtDlpIo)?;
    }
    if bytes.len() > limit {
        return Err(StreamError::YtDlpOutputLimit { limit });
    }
    Ok(bytes)
}

/// Run a child with an explicit wall-clock and output budget. On timeout the
/// child is killed and reaped; on output overflow it is killed by
/// `kill_on_drop` when the returning future drops the handle.
async fn run_bounded_command(
    command: Command,
    timeout: Duration,
    output_limit: usize,
    executor: &gpui::BackgroundExecutor,
) -> Result<BoundedProcessOutput, StreamError> {
    run_bounded_command_with_timer(command, timeout, output_limit, executor.timer(timeout)).await
}

async fn run_bounded_command_with_timer(
    mut command: Command,
    timeout: Duration,
    output_limit: usize,
    timer: impl std::future::Future<Output = ()>,
) -> Result<BoundedProcessOutput, StreamError> {
    enum Outcome {
        Done(Result<BoundedProcessOutput, StreamError>),
        TimedOut,
    }

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(StreamError::YtDlpSpawn)?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let wait = async {
        let status = async { child.status().await.map_err(StreamError::YtDlpIo) };
        let output = futures::future::try_join3(
            read_capped(stdout, output_limit),
            read_capped(stderr, output_limit),
            status,
        )
        .await
        .map(|(stdout, stderr, status)| BoundedProcessOutput {
            status,
            stdout,
            stderr,
        });
        Outcome::Done(output)
    };
    let expire = async {
        timer.await;
        Outcome::TimedOut
    };

    match wait.or(expire).await {
        Outcome::Done(output) => output,
        Outcome::TimedOut => {
            let _ = child.kill();
            let _ = child.status().await;
            Err(StreamError::YtDlpTimeout(timeout))
        }
    }
}

/// Run `yt-dlp -g` to resolve the direct stream URL(s) for a video page.
///
/// `-g` (get-url) prints the direct media URL(s) to stdout without
/// downloading. `--no-playlist` prevents resolving an entire playlist when
/// the URL is a playlist entry. The format selector prefers a merged
/// best-video+best-audio pair (capped at 720p) over a single progressive
/// file: DASH-only sources (most modern YouTube) print two URLs — video
/// then audio — which the player opens as two FFmpeg inputs. A progressive
/// source prints one URL that already carries audio.
async fn resolve_with_yt_dlp(
    url: &str,
    max_height: u32,
    executor: &gpui::BackgroundExecutor,
) -> Result<StreamUrls, StreamError> {
    let ytdlp = newest_yt_dlp_binary(executor)
        .await
        .ok_or(StreamError::YtDlpNotFound)?;
    resolve_with_yt_dlp_binary_at_height(url, &ytdlp, max_height, executor).await
}

async fn resolve_with_yt_dlp_binary_at_height(
    url: &str,
    ytdlp: &str,
    max_height: u32,
    executor: &gpui::BackgroundExecutor,
) -> Result<StreamUrls, StreamError> {
    resolve_with_yt_dlp_binary_budget_with_timer(
        url,
        ytdlp,
        max_height,
        hkask_media::media_limits::YT_DLP_TIMEOUT,
        hkask_media::media_limits::YT_DLP_MAX_OUTPUT_BYTES,
        executor.timer(hkask_media::media_limits::YT_DLP_TIMEOUT),
    )
    .await
}

async fn resolve_with_yt_dlp_binary_budget_with_timer(
    url: &str,
    ytdlp: &str,
    max_height: u32,
    timeout: Duration,
    output_limit: usize,
    timer: impl std::future::Future<Output = ()>,
) -> Result<StreamUrls, StreamError> {
    let canonical = canonical_network_url(url)?;
    let selector = format_selector(max_height);
    let mut command = Command::new(ytdlp);
    command.args([
        "-g",
        "-f",
        &selector,
        "--no-playlist",
        "--no-update",
        &canonical,
    ]);
    let output = run_bounded_command_with_timer(command, timeout, output_limit, timer).await?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let issue = hkask_media::ytdlp::classify_stderr(&stderr)
            .unwrap_or(hkask_media::ytdlp::YtDlpIssue::Other);
        return Err(StreamError::YtDlp(issue));
    }
    let warning = hkask_media::ytdlp::classify_stderr(&stderr)
        .filter(|issue| *issue != hkask_media::ytdlp::YtDlpIssue::Other)
        .map(|issue| issue.actionable_message().to_string());

    let stdout = String::from_utf8_lossy(&output.stdout);
    let urls: Vec<String> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();

    match urls.as_slice() {
        [video] => Ok(StreamUrls {
            video: video.clone(),
            audio: None,
            warning,
        }),
        // DASH: yt-dlp prints the video URL first, then the audio URL.
        [video, audio, ..] => Ok(StreamUrls {
            video: video.clone(),
            audio: Some(audio.clone()),
            warning,
        }),
        [] => Err(StreamError::NoOutputUrl),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_client::StatusCode;

    #[test]
    fn detects_direct_video_urls() {
        assert!(is_direct_video_url("https://example.com/video.mp4"));
        assert!(is_direct_video_url("https://example.com/video.webm"));
        assert!(!is_direct_video_url(
            "https://example.com/path/to/stream.m3u8"
        ));
        assert!(!is_direct_video_url("https://example.com/manifest.mpd"));
        assert!(is_direct_video_url(
            "https://example.com/video.mp4?token=abc123"
        ));
        assert!(is_direct_video_url("https://example.com/video.mp4#t=10"));
    }

    /// expect: "A public HLS/DASH manifest cannot make FFmpeg fetch
    /// unvalidated segment URLs" [P4]
    #[gpui::test]
    async fn manifests_are_rejected_before_ffmpeg_can_fetch_segments(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.executor().allow_parking();
        let executor = cx.background_executor.clone();
        for url in [
            "https://93.184.216.34/playlist.m3u8",
            "https://93.184.216.34/manifest.mpd?token=abc",
        ] {
            let error = resolve_stream_urls_with_height(url, DEFAULT_STREAM_MAX_HEIGHT, &executor)
                .await
                .expect_err("manifest must be refused");
            assert!(
                matches!(error, StreamError::ManifestNotStreamable),
                "{url}: unexpected error: {error}"
            );
        }
    }

    #[test]
    fn rejects_platform_page_urls() {
        assert!(!is_direct_video_url(
            "https://www.youtube.com/watch?v=4ec0lSd7qH4"
        ));
        assert!(!is_direct_video_url("https://vimeo.com/123456"));
        assert!(!is_direct_video_url("https://example.com/page.html"));
        assert!(!is_direct_video_url("https://example.com/"));
    }

    #[test]
    fn format_selector_uses_the_configured_height() {
        assert_eq!(format_selector(720), "bv*[height<=720]+ba/b[height<=720]/b");
        assert_eq!(
            format_selector(1080),
            "bv*[height<=1080]+ba/b[height<=1080]/b"
        );
        assert_eq!(format_selector(0), "bv*[height<=1]+ba/b[height<=1]/b");
    }

    #[test]
    fn canonical_network_url_neutralizes_yt_dlp_parser_differentials() {
        assert_eq!(
            canonical_network_url("http://example.com\\@127.0.0.1:18081/watch").expect("canonical"),
            "http://example.com/@127.0.0.1:18081/watch"
        );
        assert!(canonical_network_url("http://user@example.com/watch").is_err());
    }

    #[gpui::test]
    async fn passes_through_direct_video_urls(cx: &mut gpui::TestAppContext) {
        cx.executor().allow_parking();
        let executor = cx.background_executor.clone();
        let url = "https://93.184.216.34/video.mp4";
        let resolved = resolve_stream_urls_with_height(url, DEFAULT_STREAM_MAX_HEIGHT, &executor)
            .await
            .expect("direct URL resolves");
        assert_eq!(
            resolved,
            StreamUrls {
                video: url.to_string(),
                audio: None,
                warning: None,
            }
        );
    }

    /// The fake yt-dlp scripts are written once per test process, before any
    /// test can spawn one. Writing a script while another test's child is
    /// between fork and exec lets that child inherit the write fd; the
    /// writer's own exec then fails `ETXTBSY` ("Text file busy"). Keeping the
    /// scripts static removes the write/spawn overlap entirely.
    #[cfg(unix)]
    struct FakeYtDlp {
        _directory: tempfile::TempDir,
        canonical_url: String,
        auth_failure: String,
        js_warning: String,
        timeout: String,
        over_budget: String,
        timeout_marker: std::path::PathBuf,
    }

    #[cfg(unix)]
    static FAKE_YT_DLP: std::sync::OnceLock<FakeYtDlp> = std::sync::OnceLock::new();

    #[cfg(unix)]
    fn fake_ytdlp_scripts() -> &'static FakeYtDlp {
        use std::os::unix::fs::PermissionsExt as _;

        FAKE_YT_DLP.get_or_init(|| {
            let directory = tempfile::tempdir().expect("fake yt-dlp tempdir");
            let write = |name: &str, body: &str| {
                let executable = directory.path().join(name);
                std::fs::write(&executable, format!("#!/bin/sh\n{body}\n"))
                    .expect("write fake yt-dlp");
                let mut permissions = std::fs::metadata(&executable)
                    .expect("fake yt-dlp metadata")
                    .permissions();
                permissions.set_mode(0o755);
                std::fs::set_permissions(&executable, permissions).expect("chmod fake yt-dlp");
                executable.to_string_lossy().into_owned()
            };
            let timeout_marker = directory.path().join("child-survived");
            let timeout_body = format!(
                "sleep 1; printf survived > '{}'",
                timeout_marker.display()
            );
            FakeYtDlp {
                canonical_url: write(
                    "canonical-yt-dlp",
                    "for arg in \"$@\"; do last=\"$arg\"; done; echo \"$last\"",
                ),
                auth_failure: write(
                    "auth-failure-yt-dlp",
                    "echo 'ERROR: Sign in to confirm your age' >&2; exit 1",
                ),
                js_warning: write(
                    "js-warning-yt-dlp",
                    "echo 'WARNING: No supported JavaScript runtime could be found; some formats may be missing' >&2; echo 'https://93.184.216.34/video.mp4'",
                ),
                timeout: write("timeout-yt-dlp", &timeout_body),
                over_budget: write("over-budget-yt-dlp", "head -c 8192 /dev/zero"),
                timeout_marker,
                _directory: directory,
            }
        })
    }

    #[cfg(unix)]
    async fn test_resolve_with_yt_dlp_budget(
        url: &str,
        ytdlp: &str,
        max_height: u32,
        timeout: Duration,
        output_limit: usize,
    ) -> Result<StreamUrls, StreamError> {
        resolve_with_yt_dlp_binary_budget_with_timer(
            url,
            ytdlp,
            max_height,
            timeout,
            output_limit,
            smol::unblock(move || std::thread::sleep(timeout)),
        )
        .await
    }

    /// expect: yt-dlp receives the canonical URL, not a parser-differential
    /// spelling whose host it could interpret differently. [P4]
    #[cfg(unix)]
    #[test]
    fn yt_dlp_receives_the_canonical_url() -> anyhow::Result<()> {
        let binary = &fake_ytdlp_scripts().canonical_url;
        let resolved = smol::block_on(test_resolve_with_yt_dlp_budget(
            "http://example.com\\@127.0.0.1:18081/watch",
            binary,
            DEFAULT_STREAM_MAX_HEIGHT,
            hkask_media::media_limits::YT_DLP_TIMEOUT,
            hkask_media::media_limits::YT_DLP_MAX_OUTPUT_BYTES,
        ))
        .map_err(anyhow::Error::msg)?;
        assert_eq!(resolved.video, "http://example.com/@127.0.0.1:18081/watch");
        Ok(())
    }

    /// expect: A platform-resolution failure remains actionable without leaking stderr.
    /// [P1] Motivating: users see why a stream cannot open, not a decoder error or signed URL.
    #[cfg(unix)]
    #[test]
    fn platform_resolution_failure_is_classified_without_host_mutation() -> anyhow::Result<()> {
        let binary = &fake_ytdlp_scripts().auth_failure;
        let error = smol::block_on(test_resolve_with_yt_dlp_budget(
            "https://www.youtube.com/watch?v=example",
            binary,
            DEFAULT_STREAM_MAX_HEIGHT,
            hkask_media::media_limits::YT_DLP_TIMEOUT,
            hkask_media::media_limits::YT_DLP_MAX_OUTPUT_BYTES,
        ))
        .expect_err("authorization must fail");
        assert!(error.to_string().contains("denied access"));
        assert!(!error.to_string().contains("Sign in to confirm"));
        Ok(())
    }

    /// expect: Successful degraded extraction remains visible and playback-capable.
    /// [P1] Motivating: missing runtime support must not disappear on exit status zero.
    #[cfg(unix)]
    #[test]
    fn successful_javascript_degradation_is_returned_as_warning() -> anyhow::Result<()> {
        let binary = &fake_ytdlp_scripts().js_warning;
        let resolved = smol::block_on(test_resolve_with_yt_dlp_budget(
            "https://www.youtube.com/watch?v=example",
            binary,
            DEFAULT_STREAM_MAX_HEIGHT,
            hkask_media::media_limits::YT_DLP_TIMEOUT,
            hkask_media::media_limits::YT_DLP_MAX_OUTPUT_BYTES,
        ))
        .map_err(anyhow::Error::msg)?;
        assert_eq!(resolved.video, "https://93.184.216.34/video.mp4");
        assert!(
            resolved
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("JavaScript runtime"))
        );
        Ok(())
    }

    /// A timed-out yt-dlp child is killed, not left running to finish its
    /// script after the caller has returned.
    #[cfg(unix)]
    #[test]
    fn yt_dlp_timeout_kills_the_child() -> anyhow::Result<()> {
        let scripts = fake_ytdlp_scripts();
        let _ = std::fs::remove_file(&scripts.timeout_marker);
        let started = std::time::Instant::now();
        let error = smol::block_on(test_resolve_with_yt_dlp_budget(
            "https://example.com/watch",
            &scripts.timeout,
            DEFAULT_STREAM_MAX_HEIGHT,
            Duration::from_millis(100),
            1024,
        ))
        .expect_err("the sleeping child must time out");
        assert!(matches!(error, StreamError::YtDlpTimeout(_)), "{error}");
        assert!(started.elapsed() < Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(1_200));
        assert!(
            !scripts.timeout_marker.exists(),
            "killed child continued and wrote its marker"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn yt_dlp_output_over_budget_is_refused() -> anyhow::Result<()> {
        let binary = &fake_ytdlp_scripts().over_budget;
        let error = smol::block_on(test_resolve_with_yt_dlp_budget(
            "https://example.com/watch",
            binary,
            DEFAULT_STREAM_MAX_HEIGHT,
            Duration::from_secs(5),
            1024,
        ))
        .expect_err("oversized stdout must fail");
        assert!(
            matches!(error, StreamError::YtDlpOutputLimit { limit: 1024 }),
            "{error}"
        );
        Ok(())
    }

    #[test]
    fn widget_uses_shared_version_and_tie_policy() {
        let current = hkask_media::ytdlp::parse_version("2026.08.19").expect("version parses");
        assert!(!hkask_media::ytdlp::candidate_is_preferred(
            &current, &current
        ));
        assert!(hkask_media::ytdlp::candidate_is_preferred(
            &[2026, 8, 20],
            &current
        ));
    }

    fn probe_response(
        status: StatusCode,
        location: Option<&str>,
    ) -> http_client::Response<AsyncBody> {
        let mut builder = http_client::Response::builder().status(status);
        if let Some(location) = location {
            builder = builder.header("location", location);
        }
        builder.body(AsyncBody::default()).expect("response")
    }

    fn stream_urls(video: &str) -> StreamUrls {
        StreamUrls {
            video: video.to_string(),
            audio: None,
            warning: None,
        }
    }

    fn resolve_for_test(
        client: &Arc<dyn HttpClient>,
        url: &str,
    ) -> Result<StreamUrls, StreamError> {
        smol::block_on(resolve_stream_redirects(client, url, stream_urls(url)))
    }

    #[test]
    fn redirect_probe_follows_get_redirects_to_the_final_url() {
        use std::sync::Mutex;

        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(move |request| {
            let method = request.method().clone();
            let has_range = request.headers().contains_key("range");
            let mut seen = seen.lock().unwrap();
            seen.push((method, has_range));
            let response = if seen.len() == 1 {
                probe_response(StatusCode::FOUND, Some("https://93.184.216.35/final.mp4"))
            } else {
                probe_response(StatusCode::PARTIAL_CONTENT, None)
            };
            async move { Ok(response) }
        });

        let resolved = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect("redirect resolves");

        assert_eq!(resolved.video, "https://93.184.216.35/final.mp4");
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        // GET, not HEAD: Blossom answers HEAD with 200 and GET with the
        // redirect the player must follow.
        assert_eq!(requests[0].0, http_client::Method::GET);
        assert!(requests[0].1, "the probe carries the Range header");
        assert_eq!(requests[1].0, http_client::Method::GET);
    }

    #[test]
    fn platform_resolved_urls_are_not_probed() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
            async { Ok(probe_response(StatusCode::OK, None)) }
        });
        let platform = "https://rr1---sn.googlevideo.com/videoplayback?id=abc";

        let resolved = smol::block_on(resolve_stream_redirects(
            &client,
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            StreamUrls {
                video: platform.to_string(),
                audio: None,
                warning: None,
            },
        ))
        .expect("a platform URL passes through");

        assert_eq!(resolved.video, platform);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "a yt-dlp-resolved platform URL is not probed"
        );
    }

    #[test]
    fn extensionless_passthrough_is_probed() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|request| {
            let response = if request.uri().path() == "/final" {
                probe_response(StatusCode::OK, None)
            } else {
                probe_response(StatusCode::FOUND, Some("https://93.184.216.35/final"))
            };
            async move { Ok(response) }
        });
        let original = "https://93.184.216.34/extensionless";

        let resolved = smol::block_on(resolve_stream_redirects(
            &client,
            original,
            stream_urls(original),
        ))
        .expect("an extensionless passthrough resolves its redirect");

        assert_eq!(resolved.video, "https://93.184.216.35/final");
    }

    #[test]
    fn redirect_probe_refuses_a_private_redirect_target() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(
                StatusCode::FOUND,
                Some("https://127.0.0.1/secret.mp4"),
            ))
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("a loopback redirect target must be refused");

        assert!(matches!(error, StreamError::UnsafeUrl(_)), "{error}");
    }

    #[test]
    fn redirect_probe_surfaces_http_errors() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(StatusCode::NOT_FOUND, None))
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("a 404 must be surfaced");

        assert!(matches!(error, StreamError::HttpStatus(404)), "{error}");
    }

    #[test]
    fn redirect_probe_http_403_falls_back_to_the_original_url() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(StatusCode::FORBIDDEN, None))
        });

        let resolved = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect("a probe refusal must not take away a URL FFmpeg may open");

        assert_eq!(resolved.video, "https://93.184.216.34/video.mp4");
        let warning = resolved.warning.expect("the fallback is surfaced");
        assert!(warning.contains("403"), "{warning}");
    }

    #[test]
    fn redirect_probe_transport_failure_falls_back_to_the_original_url() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Err(anyhow::anyhow!("probe transport is down"))
        });

        let resolved = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect("a probe transport failure must not take away the URL");

        assert_eq!(resolved.video, "https://93.184.216.34/video.mp4");
        let warning = resolved.warning.expect("the fallback is surfaced");
        assert!(warning.contains("probe transport is down"), "{warning}");
    }

    #[test]
    fn redirect_probe_404_is_not_hidden() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(StatusCode::NOT_FOUND, None))
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("a gone URL must be surfaced, not retried blindly");

        assert!(matches!(error, StreamError::HttpStatus(404)), "{error}");
    }

    #[test]
    fn redirect_probe_bounds_the_chain() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(
                StatusCode::FOUND,
                Some("https://93.184.216.34/video.mp4"),
            ))
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("an endless redirect chain must be bounded");

        assert!(
            matches!(error, StreamError::TooManyRedirects(MAX_MEDIA_REDIRECTS)),
            "{error}"
        );
    }

    #[test]
    fn redirect_probe_retries_without_range_when_refused() {
        use std::sync::Mutex;

        let ranges = Arc::new(Mutex::new(Vec::new()));
        let seen = ranges.clone();
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(move |request| {
            let has_range = request.headers().contains_key("range");
            seen.lock().unwrap().push(has_range);
            let response = if has_range {
                probe_response(StatusCode::FORBIDDEN, None)
            } else {
                probe_response(StatusCode::OK, None)
            };
            async move { Ok(response) }
        });

        let resolved = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect("the un-ranged retry resolves");

        assert_eq!(resolved.video, "https://93.184.216.34/video.mp4");
        assert_eq!(*ranges.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn redirect_probe_refuses_a_manifest_target() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|request| {
            let response = if request.uri().path().ends_with(".m3u8") {
                probe_response(StatusCode::OK, None)
            } else {
                probe_response(
                    StatusCode::FOUND,
                    Some("https://93.184.216.35/playlist.m3u8"),
                )
            };
            async move { Ok(response) }
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("a redirect to an HLS manifest must be refused");

        assert!(
            matches!(error, StreamError::ManifestNotStreamable),
            "{error}"
        );
    }

    #[test]
    fn redirect_probe_requires_a_location_header() {
        let client: Arc<dyn HttpClient> = http_client::FakeHttpClient::create(|_| async {
            Ok(probe_response(StatusCode::FOUND, None))
        });

        let error = resolve_for_test(&client, "https://93.184.216.34/video.mp4")
            .expect_err("a redirect without Location must be surfaced");

        assert!(
            matches!(error, StreamError::MissingRedirectLocation),
            "{error}"
        );
    }
}
