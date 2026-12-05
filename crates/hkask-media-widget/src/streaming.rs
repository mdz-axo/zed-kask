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

use smol::process::Command;
use std::net::ToSocketAddrs as _;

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
}

/// Default maximum stream height (720p) for platform video resolution.
pub use hkask_media::media_limits::DEFAULT_STREAM_MAX_HEIGHT;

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

    let resolved = resolve_with_yt_dlp(&canonical, max_height).await?;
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
async fn newest_yt_dlp_binary() -> Option<String> {
    let mut candidates = vec![hkask_media::ytdlp::PATH_CANDIDATE.to_string()];
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(format!(
            "{home}/{}",
            hkask_media::ytdlp::USER_CANDIDATE_SUFFIX
        ));
    }
    candidates.extend(
        hkask_media::ytdlp::SYSTEM_CANDIDATES
            .iter()
            .map(|candidate| (*candidate).to_string()),
    );

    let mut best: Option<(String, Vec<u64>)> = None;
    for candidate in candidates {
        let output = Command::new(&candidate).arg("--version").output().await;
        let Ok(output) = output else { continue };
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

/// Run `yt-dlp -g` to resolve the direct stream URL(s) for a video page.
///
/// `-g` (get-url) prints the direct media URL(s) to stdout without
/// downloading. `--no-playlist` prevents resolving an entire playlist when
/// the URL is a playlist entry. The format selector prefers a merged
/// best-video+best-audio pair (capped at 720p) over a single progressive
/// file: DASH-only sources (most modern YouTube) print two URLs — video
/// then audio — which the player opens as two FFmpeg inputs. A progressive
/// source prints one URL that already carries audio.
async fn resolve_with_yt_dlp(url: &str, max_height: u32) -> Result<StreamUrls, StreamError> {
    let ytdlp = newest_yt_dlp_binary()
        .await
        .ok_or(StreamError::YtDlpNotFound)?;
    resolve_with_yt_dlp_binary_at_height(url, &ytdlp, max_height).await
}

async fn resolve_with_yt_dlp_binary_at_height(
    url: &str,
    ytdlp: &str,
    max_height: u32,
) -> Result<StreamUrls, StreamError> {
    let canonical = canonical_network_url(url)?;
    let selector = format_selector(max_height);
    let output = Command::new(ytdlp)
        .args([
            "-g",
            "-f",
            &selector,
            "--no-playlist",
            "--no-update",
            &canonical,
        ])
        .output()
        .await
        .map_err(StreamError::YtDlpSpawn)?;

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
    #[test]
    fn manifests_are_rejected_before_ffmpeg_can_fetch_segments() {
        for url in [
            "https://93.184.216.34/playlist.m3u8",
            "https://93.184.216.34/manifest.mpd?token=abc",
        ] {
            let error = smol::block_on(resolve_stream_urls_with_height(
                url,
                DEFAULT_STREAM_MAX_HEIGHT,
            ))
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

    #[test]
    fn passes_through_direct_video_urls() {
        let url = "https://93.184.216.34/video.mp4";
        let resolved = smol::block_on(async {
            resolve_stream_urls_with_height(url, DEFAULT_STREAM_MAX_HEIGHT).await
        })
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

    #[cfg(unix)]
    fn fake_ytdlp(body: &str) -> anyhow::Result<(tempfile::TempDir, String)> {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir()?;
        let executable = directory.path().join("yt-dlp");
        std::fs::write(&executable, format!("#!/bin/sh\n{body}\n"))?;
        let mut permissions = std::fs::metadata(&executable)?.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&executable, permissions)?;
        Ok((directory, executable.to_string_lossy().into_owned()))
    }

    /// expect: yt-dlp receives the canonical URL, not a parser-differential
    /// spelling whose host it could interpret differently. [P4]
    #[cfg(unix)]
    #[test]
    fn yt_dlp_receives_the_canonical_url() -> anyhow::Result<()> {
        let (_directory, binary) =
            fake_ytdlp("for arg in \"$@\"; do last=\"$arg\"; done; echo \"$last\"")?;
        let resolved = smol::block_on(resolve_with_yt_dlp_binary_at_height(
            "http://example.com\\@127.0.0.1:18081/watch",
            &binary,
            DEFAULT_STREAM_MAX_HEIGHT,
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
        let (_directory, binary) =
            fake_ytdlp("echo 'ERROR: Sign in to confirm your age' >&2; exit 1")?;
        let error = smol::block_on(resolve_with_yt_dlp_binary_at_height(
            "https://www.youtube.com/watch?v=example",
            &binary,
            DEFAULT_STREAM_MAX_HEIGHT,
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
        let (_directory, binary) = fake_ytdlp(
            "echo 'WARNING: No supported JavaScript runtime could be found; some formats may be missing' >&2; echo 'https://93.184.216.34/video.mp4'",
        )?;
        let resolved = smol::block_on(resolve_with_yt_dlp_binary_at_height(
            "https://www.youtube.com/watch?v=example",
            &binary,
            DEFAULT_STREAM_MAX_HEIGHT,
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
}
