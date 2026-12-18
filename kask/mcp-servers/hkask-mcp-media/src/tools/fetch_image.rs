//! One labelled-click image fetch, for reading surfaces.
//!
//! `media_fetch_image` is the fetch behind the nostr panel's labelled
//! click: one image over HTTPS from a public host, into a content-addressed
//! cache under the artifacts dir (`media-mcp/image-cache` — the
//! `agent_paths::mcp_artifacts_subdir` route, which names `cache` as an
//! artifact type), never into the gallery: one-off reading material is
//! not a curated asset.
//!
//! Bounds (operator approval 2026-11-16): https only, public hosts only
//! (no loopback, private, or link-local destination, no embedded
//! credentials — the same `validate_download_url` preflight every other
//! download path runs), no redirects, a 60 s connection bound, and a
//! 10 MiB byte cap. The response must declare an `image/*` type and carry
//! bytes the `image` crate can measure, so a lying content type never
//! reaches the cache.
//!
//! The cache is content-addressed: the image bytes live at
//! `<sha256(bytes)>.<ext>` and a per-URL sidecar records which content a
//! URL fetched, so the name of a cached file is checkable against its own
//! bytes. A hit re-hashes the file and refetches on mismatch — a corrupted
//! cache entry heals instead of showing.

use std::path::{Path, PathBuf};

use crate::types::MediaFetchImageRequest;
use crate::*;
use hkask_types::agent_paths;
use hkask_types::hashing::{sha256_bytes, sha256_file};

/// The most bytes one fetched image may carry (operator-approved cap).
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Where the cache lives, under the artifacts dir. Not the gallery: one-off
/// reading material never becomes a curated asset.
fn image_cache_dir() -> Result<PathBuf, McpToolError> {
    let dir = agent_paths::resolve_under_artifacts_dir(&agent_paths::mcp_artifacts_subdir(
        "media",
        "image-cache",
    ));
    std::fs::create_dir_all(&dir).map_err(|error| {
        McpToolError::internal(format!("create the image cache directory: {error}"))
    })?;
    Ok(dir)
}

/// The scheme policy for one image URL. `allow_fixture` admits plain `http`
/// on loopback for the local test fixtures — the same carve-out
/// [`crate::assets::validate_download_url`] carries for the host; a
/// production build passes `false` and fetches `https` only.
fn image_url_scheme_admitted(parsed: &reqwest::Url, allow_fixture: bool) -> bool {
    if parsed.scheme() == "https" {
        return true;
    }
    allow_fixture
        && parsed.scheme() == "http"
        && matches!(parsed.host_str(), Some("127.0.0.1" | "::1" | "[::1]"))
}

/// The URL gate, before any network contact: the scheme policy and the
/// no-credentials rule. Each refusal names its rule — never the URL, which
/// is third-party text that may carry credentials (the SSRF layer's own
/// rule: a rejection never retains the address it refused).
fn require_image_url(url: &str, allow_fixture: bool) -> Result<(), McpToolError> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|error| McpToolError::invalid_argument(format!("not a URL: {error}")))?;
    if !image_url_scheme_admitted(&parsed, allow_fixture) {
        return Err(McpToolError::invalid_argument(format!(
            "only https image URLs are fetched, not {}",
            parsed.scheme()
        )));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(McpToolError::invalid_argument(
            "the URL carries a user name or password: image URLs with embedded credentials are refused"
                .to_string(),
        ));
    }
    Ok(())
}

/// One fetched image: where it sits locally, what it claims to be, how
/// big it is, and whether this call contacted the network.
#[derive(Debug)]
struct FetchedImage {
    path: PathBuf,
    content_type: String,
    bytes: u64,
    cached: bool,
}

/// The per-URL cache sidecar: which content a URL fetched, and what the
/// server declared it to be.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct CacheMeta {
    content_sha256: String,
    content_type: String,
}

impl CacheMeta {
    fn read(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }
}

/// What one retention sweep removed or declined to touch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct CachePruneOutcome {
    sidecars_removed: usize,
    content_removed: usize,
    entries_skipped: usize,
}

/// `0` means "keep until explicitly cleared" (the same convention as
/// `kask.memory.forgetting_days`); any other value is a whole-day age bound.
fn retention_max_age(retention_days: u32) -> Option<std::time::Duration> {
    (retention_days > 0).then(|| std::time::Duration::from_secs(u64::from(retention_days) * 86_400))
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn is_sidecar_name(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(is_sha256_hex)
}

fn is_content_name(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    is_sha256_hex(stem)
        && !extension.is_empty()
        && extension.len() <= 8
        && extension
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn age_exceeds(
    metadata: &std::fs::Metadata,
    now: std::time::SystemTime,
    max_age: std::time::Duration,
) -> bool {
    metadata
        .modified()
        .ok()
        .is_some_and(|modified| now.duration_since(modified).unwrap_or_default() > max_age)
}

/// Remove expired URL sidecars and content no surviving sidecar references.
///
/// The cache is content-addressed, so a content file may be shared by several
/// URLs: a sidecar is expired on its own age, but content is removed only when
/// no surviving sidecar names it. A surviving sidecar that cannot be parsed
/// makes the reference set unknown, so content removal stops (fail closed).
/// Unknown files and symlinks are left alone; a fetch writes content before
/// its sidecar, so only aged orphans are collected.
fn prune_image_cache(
    dir: &Path,
    max_age: std::time::Duration,
    now: std::time::SystemTime,
) -> std::io::Result<CachePruneOutcome> {
    let mut outcome = CachePruneOutcome::default();
    let mut surviving_sidecars = Vec::new();
    let mut content_candidates: Vec<(PathBuf, std::fs::Metadata)> = Vec::new();

    for entry in std::fs::read_dir(dir)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => {
                outcome.entries_skipped += 1;
                continue;
            }
        };
        let Ok(file_type) = entry.file_type() else {
            outcome.entries_skipped += 1;
            continue;
        };
        if file_type.is_symlink() || !file_type.is_file() {
            outcome.entries_skipped += 1;
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            outcome.entries_skipped += 1;
            continue;
        };
        let path = entry.path();
        if is_sidecar_name(name) {
            let Ok(metadata) = entry.metadata() else {
                outcome.entries_skipped += 1;
                continue;
            };
            if age_exceeds(&metadata, now, max_age) {
                match std::fs::remove_file(&path) {
                    Ok(()) => outcome.sidecars_removed += 1,
                    Err(_) => outcome.entries_skipped += 1,
                }
            } else {
                surviving_sidecars.push(path);
            }
        } else if is_content_name(name) {
            match entry.metadata() {
                Ok(metadata) => content_candidates.push((path, metadata)),
                Err(_) => outcome.entries_skipped += 1,
            }
        } else {
            outcome.entries_skipped += 1;
        }
    }

    let mut referenced = std::collections::HashSet::new();
    for sidecar in &surviving_sidecars {
        let Some(meta) = CacheMeta::read(sidecar) else {
            return Ok(outcome);
        };
        referenced.insert(content_file_name(&meta.content_sha256, &meta.content_type));
    }

    for (path, metadata) in content_candidates {
        let is_referenced = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| referenced.contains(name));
        if !is_referenced && age_exceeds(&metadata, now, max_age) {
            match std::fs::remove_file(&path) {
                Ok(()) => outcome.content_removed += 1,
                Err(_) => outcome.entries_skipped += 1,
            }
        }
    }
    Ok(outcome)
}

const CACHE_PRUNE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(3600);
static LAST_CACHE_PRUNE: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

fn log_prune_outcome(result: std::io::Result<CachePruneOutcome>) {
    match result {
        Ok(outcome) => {
            if outcome.sidecars_removed > 0 || outcome.content_removed > 0 {
                tracing::info!(
                    target: "hkask.mcp.media",
                    sidecars_removed = outcome.sidecars_removed,
                    content_removed = outcome.content_removed,
                    entries_skipped = outcome.entries_skipped,
                    "pruned the reading-image cache"
                );
            }
        }
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.media",
                %error,
                "reading-image cache pruning failed"
            );
        }
    }
}

/// Sweep at most once per [`CACHE_PRUNE_INTERVAL`] per process. A failure is
/// logged, never propagated: cache cleanup must not fail an image fetch.
fn prune_image_cache_if_due(dir: &Path, retention_days: u32) {
    let Some(max_age) = retention_max_age(retention_days) else {
        return;
    };
    let now = std::time::Instant::now();
    {
        let mut last = LAST_CACHE_PRUNE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.is_some_and(|previous| now.duration_since(previous) < CACHE_PRUNE_INTERVAL) {
            return;
        }
        *last = Some(now);
    }
    log_prune_outcome(prune_image_cache(
        dir,
        max_age,
        std::time::SystemTime::now(),
    ));
}

/// Startup sweep: the server is request-driven and has no scheduler, so the
/// process start is one deterministic retention point (the same pattern as
/// the FFmpeg scratch cleanup). The pre-lookup sweep covers long-running
/// processes.
pub(crate) fn prune_image_cache_on_startup(retention_days: u32) {
    let Some(max_age) = retention_max_age(retention_days) else {
        return;
    };
    match image_cache_dir() {
        Ok(dir) => {
            *LAST_CACHE_PRUNE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(std::time::Instant::now());
            log_prune_outcome(prune_image_cache(
                &dir,
                max_age,
                std::time::SystemTime::now(),
            ));
        }
        Err(error) => {
            tracing::warn!(
                target: "hkask.mcp.media",
                %error,
                "reading-image cache directory is unavailable for pruning"
            );
        }
    }
}

/// The effective `kask.media.cache_days`, resolved once per process. A
/// malformed value warns and falls back to the shared default.
pub(crate) fn configured_cache_days() -> u32 {
    static DAYS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *DAYS.get_or_init(|| {
        hkask_mcp_server::parse_env_warn(
            "HKASK_MEDIA_CACHE_DAYS",
            hkask_media::media_limits::DEFAULT_CACHE_DAYS,
        )
    })
}

#[cfg(test)]
fn reset_cache_prune_guard() {
    *LAST_CACHE_PRUNE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// The file name a fetched image's bytes live at: the hash of those bytes,
/// so the name is checkable against the content, and the declared type's
/// subtype as the extension.
fn content_file_name(content_sha256: &str, content_type: &str) -> String {
    let subtype = content_type
        .strip_prefix("image/")
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(8)
        .collect::<String>();
    let extension = if subtype.is_empty() { "img" } else { &subtype };
    format!("{content_sha256}.{extension}")
}

/// Write bytes under `name` in `dir`, through a unique sibling temp file
/// and an atomic rename, so the cache never holds a partial image under a
/// content-addressed name. Concurrent writers (including separate server
/// processes sharing the artifacts directory) each get their own temp
/// file; a writer that loses the publish race treats the already-published
/// identical content as success.
fn persist(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, McpToolError> {
    let final_path = dir.join(name);
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|error| {
        McpToolError::internal(format!(
            "create a temp file for {}: {error}",
            final_path.display()
        ))
    })?;
    std::io::Write::write_all(&mut temp, bytes).map_err(|error| {
        McpToolError::internal(format!(
            "persist the fetched image {}: {error}",
            final_path.display()
        ))
    })?;
    match temp.persist(&final_path) {
        Ok(_) => Ok(final_path),
        Err(error) => {
            let already_published = std::fs::metadata(&final_path)
                .is_ok_and(|metadata| metadata.is_file())
                && sha256_file(&final_path).is_ok_and(|hash| hash == sha256_bytes(bytes));
            if already_published {
                Ok(final_path)
            } else {
                Err(McpToolError::internal(format!(
                    "persist the fetched image {}: {}",
                    final_path.display(),
                    error.error
                )))
            }
        }
    }
}

/// Fetch one image, or serve it from the cache when this URL's content is
/// already there. [`FetchedImage`] is the whole result — the tool adds the
/// JSON shape, nothing else.
async fn fetch_image_cached(url: &str) -> Result<FetchedImage, McpToolError> {
    fetch_image_cached_with_retention(url, configured_cache_days()).await
}

/// The fetch body, with the retention policy injected so tests can exercise
/// expiry without waiting days or mutating the process environment.
async fn fetch_image_cached_with_retention(
    url: &str,
    retention_days: u32,
) -> Result<FetchedImage, McpToolError> {
    require_image_url(url, cfg!(test))?;
    // The public-host preflight (no loopback, private, or link-local
    // destination, host resolves). Its own message names the URL, so the
    // refusal the caller reads is fixed text; the detail goes to the log.
    crate::assets::validate_download_url(url, cfg!(test))
        .await
        .map_err(|error| {
            tracing::warn!(
                target: "hkask.mcp.media",
                %url,
                %error,
                "image fetch refused by the URL preflight"
            );
            McpToolError::invalid_argument(
                "the image URL is refused: only a public host is fetched — no loopback, private, or link-local address, no embedded credentials, and the host must resolve"
                    .to_string(),
            )
        })?;
    let cache_dir = image_cache_dir()?;
    // Sweep before the lookup: pruning only after a successful insert would
    // let an expired URL keep hitting the stale sidecar.
    prune_image_cache_if_due(&cache_dir, retention_days);
    let url_key = sha256_bytes(url.as_bytes());
    let meta_path = cache_dir.join(format!("{url_key}.json"));

    if let Some(meta) = CacheMeta::read(&meta_path) {
        let content_path =
            cache_dir.join(content_file_name(&meta.content_sha256, &meta.content_type));
        let stored = std::fs::metadata(&content_path)
            .ok()
            .map(|metadata| metadata.len())
            .filter(|_| sha256_file(&content_path).is_ok_and(|hash| hash == meta.content_sha256));
        if let Some(bytes) = stored {
            return Ok(FetchedImage {
                path: content_path,
                content_type: meta.content_type,
                bytes,
                cached: true,
            });
        }
        // A sidecar whose content is gone or changed is a miss, not a
        // refusal: the next fetch rewrites both and heals the cache.
    }

    let asset = crate::assets::download_asset_with_limit(url, MAX_IMAGE_BYTES, cfg!(test))
        .await
        .map_err(map_media_error)?;
    let Some(content_type) = asset.content_type else {
        return Err(McpToolError::invalid_argument(
            "the server sent no content type; only image/* is fetched".to_string(),
        ));
    };
    if !content_type.starts_with("image/") {
        return Err(McpToolError::invalid_argument(format!(
            "the server sent {content_type}; only image/* is fetched"
        )));
    }
    let (width, height) = crate::assets::infer_image_dimensions(&asset.bytes);
    if width == 0 || height == 0 {
        return Err(McpToolError::invalid_argument(
            "the server sent bytes that are not a decodable image".to_string(),
        ));
    }
    let content_sha256 = sha256_bytes(&asset.bytes);
    let path = persist(
        &cache_dir,
        &content_file_name(&content_sha256, &content_type),
        &asset.bytes,
    )?;
    let meta = CacheMeta {
        content_sha256,
        content_type,
    };
    std::fs::write(
        &meta_path,
        serde_json::to_string(&meta).map_err(|error| {
            McpToolError::internal(format!("serialize the image cache sidecar: {error}"))
        })?,
    )
    .map_err(|error| {
        McpToolError::internal(format!(
            "write the image cache sidecar {}: {error}",
            meta_path.display()
        ))
    })?;
    Ok(FetchedImage {
        path,
        content_type: meta.content_type,
        bytes: asset.bytes.len() as u64,
        cached: false,
    })
}

#[tool_router(router = fetch_image_router, vis = "pub")]
impl MediaServer {
    /// Fetch one image for a reading surface, or serve it from the cache.
    ///
    /// This tool contacts the network once per uncached URL. A repeated
    /// URL is served from the local cache without contacting the network.
    #[tool(
        description = "Fetch one image over HTTPS from a public host into a content-addressed cache under the artifacts directory and return its local path, content type, size, and whether it came from the cache. Contacts the network once per uncached URL (never for a cached one); refuses non-https schemes, non-public hosts, embedded credentials, redirects, connections that stall past 60 s, responses over 10 MiB, and content types other than image/*. Not the gallery: fetched images are reading material, not curated assets."
    )]
    pub async fn media_fetch_image(
        &self,
        Parameters(MediaFetchImageRequest { url }): Parameters<MediaFetchImageRequest>,
    ) -> Result<String, McpToolError> {
        let url = url.trim().to_string();
        execute_tool(self, "media_fetch_image", async move {
            // Network fetch + decode is heavy work; share the four-slot
            // authority instead of bypassing it.
            let _admission = self.admit_heavy_operation()?;
            if url.is_empty() {
                return Err(McpToolError::invalid_argument("url must not be empty"));
            }
            let fetched = fetch_image_cached(&url).await?;
            Ok(serde_json::json!({
                "url": url,
                "path": fetched.path.to_string_lossy(),
                "content_type": fetched.content_type,
                "bytes": fetched.bytes,
                "cached": fetched.cached,
            }))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Points `HKASK_ARTIFACTS_DIR` at a fresh temp dir for one test and
    /// restores the prior value on drop (the `ARTIFACTS_ENV_LOCK`
    /// discipline: the tests that share the env var serialize on that
    /// lock, which each test takes first).
    struct ArtifactsEnvGuard(Option<String>);
    impl ArtifactsEnvGuard {
        fn set(path: &std::path::Path) -> Self {
            let prior = std::env::var("HKASK_ARTIFACTS_DIR").ok();
            unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", path) };
            Self(prior)
        }
    }
    impl Drop for ArtifactsEnvGuard {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => unsafe { std::env::set_var("HKASK_ARTIFACTS_DIR", value) },
                None => unsafe { std::env::remove_var("HKASK_ARTIFACTS_DIR") },
            }
        }
    }

    #[test]
    fn persist_concurrent_writers_same_content_all_succeed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let name = "abc.png";
        let bytes = b"image bytes";
        let results =
            std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for _ in 0..8 {
                    handles.push(scope.spawn(|| {
                        persist(dir.path(), name, bytes).map_err(|error| error.to_string())
                    }));
                }
                handles
                    .into_iter()
                    .map(|handle| handle.join().expect("join"))
                    .collect::<Vec<_>>()
            });
        for result in results {
            let path = result.expect("persist");
            assert_eq!(std::fs::read(path).expect("read"), bytes);
        }
    }

    #[test]
    fn persist_replaces_a_corrupt_existing_entry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let name = "abc.png";
        std::fs::write(dir.path().join(name), b"corrupt").expect("seed");
        let path = persist(dir.path(), name, b"good").expect("persist");
        assert_eq!(std::fs::read(path).expect("read"), b"good");
    }

    /// A local PNG the fixture can serve, and the fetch tool can cache.
    fn png_bytes() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::new(2, 2)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .expect("encode a 2x2 PNG");
        bytes
    }

    /// One HTTP fixture: serves `body` as `content_type` on loopback,
    /// counting every connection it serves. The fetch tool's test-build
    /// loopback carve-out (`cfg!(test)` in `validate_download_url`) is what
    /// admits this address; a production build refuses it before any
    /// connection.
    struct ServedImage {
        addr: std::net::SocketAddr,
        served: std::sync::Arc<AtomicUsize>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }
    impl ServedImage {
        fn start(content_type: &'static str, body: Vec<u8>) -> Self {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind fixture");
            let addr = listener.local_addr().expect("fixture address");
            let served = std::sync::Arc::new(AtomicUsize::new(0));
            let counter = std::sync::Arc::clone(&served);
            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let stopped = std::sync::Arc::clone(&stop);
            let thread = std::thread::spawn(move || {
                use std::io::{Read, Write};
                while !stopped.load(Ordering::SeqCst) {
                    let Ok((mut stream, _)) = listener.accept() else {
                        break;
                    };
                    let mut buffer = [0_u8; 512];
                    let _ = stream.read(&mut buffer);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&body);
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            });
            Self {
                addr,
                served,
                stop,
                thread: Some(thread),
            }
        }

        fn url(&self, path: &str) -> String {
            // Plain http on loopback: admitted only where the fixture
            // carve-out reaches (test builds); a production build refuses
            // this URL at the scheme gate.
            format!("http://{}/{path}", self.addr)
        }
    }
    impl Drop for ServedImage {
        fn drop(&mut self) {
            // Stop, then wake the accept loop so the thread can join.
            self.stop.store(true, Ordering::SeqCst);
            let _ = std::net::TcpStream::connect(self.addr);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// expect: One uncached URL contacts the network once and publishes a
    /// content-addressed file plus its sidecar; the same URL again is
    /// served from the cache without a second connection.
    #[tokio::test]
    async fn an_image_is_fetched_once_and_served_from_the_cache_after() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let image = ServedImage::start("image/png", png_bytes());
        let url = image.url("photo.png");

        let first = fetch_image_cached(&url).await.expect("the first fetch");
        assert!(!first.cached, "an uncached URL contacts the network");
        assert_eq!(first.content_type, "image/png");
        assert_eq!(first.bytes, png_bytes().len() as u64);
        assert!(first.path.exists(), "the returned path exists");
        assert_eq!(
            first.path.file_name().and_then(|name| name.to_str()),
            Some(format!("{}.png", sha256_bytes(&png_bytes())).as_str()),
            "the image lives under the hash of its own bytes"
        );

        let second = fetch_image_cached(&url).await.expect("the second fetch");
        assert!(second.cached, "a repeated URL is served from the cache");
        assert_eq!(second.path, first.path);

        assert_eq!(
            image.served.load(Ordering::SeqCst),
            1,
            "the cache served the second fetch without a connection"
        );
        let cache_dir = image_cache_dir().expect("cache dir");
        let files: Vec<_> = std::fs::read_dir(&cache_dir)
            .expect("read the cache dir")
            .collect();
        assert_eq!(files.len(), 2, "one image file and one sidecar, no more");
    }

    /// expect: Only https is fetched — the production scheme policy. The
    /// fixture carve-out admits plain http, but only on loopback, and the
    /// refusals here happen before any connection, so the fixture counts
    /// zero.
    #[tokio::test]
    async fn nothing_but_https_is_fetched() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let image = ServedImage::start("image/png", png_bytes());

        for url in [
            "http://example.com/photo.png".to_string(),
            format!("ftp://{}/photo.png", image.addr),
            "file:///etc/passwd".to_string(),
        ] {
            let refused = fetch_image_cached(&url)
                .await
                .expect_err("non-https must be refused");
            assert!(
                refused.message.contains("https"),
                "the refusal names the https rule: {refused}"
            );
        }
        assert_eq!(
            image.served.load(Ordering::SeqCst),
            0,
            "every refusal happened before any connection"
        );
    }

    /// expect: The production scheme policy is https only — the fixture
    /// carve-out admits plain http on loopback and nothing else.
    #[test]
    fn the_scheme_policy_admits_only_https_except_the_test_fixture() {
        let parse = |url: &str| reqwest::Url::parse(url).expect("parse");
        for url in ["https://example.com/x.png", "https://127.0.0.1/x.png"] {
            assert!(
                image_url_scheme_admitted(&parse(url), false),
                "production admits https anywhere: {url}"
            );
        }
        for url in [
            "http://example.com/x.png",
            "http://127.0.0.1/x.png",
            "ftp://example.com/x.png",
            "file:///etc/passwd",
        ] {
            assert!(
                !image_url_scheme_admitted(&parse(url), false),
                "production refuses everything but https: {url}"
            );
        }
        assert!(
            image_url_scheme_admitted(&parse("http://127.0.0.1/x.png"), true),
            "the fixture carve-out admits plain http on loopback"
        );
        assert!(
            !image_url_scheme_admitted(&parse("http://example.com/x.png"), true),
            "the fixture carve-out admits no public plain http"
        );
    }

    /// expect: A URL carrying credentials is refused — the carve-out that
    /// admits loopback in test builds never admits an address with a user
    /// name or password in it.
    #[tokio::test]
    async fn an_address_with_credentials_is_refused() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let image = ServedImage::start("image/png", png_bytes());
        let url = format!("http://user:pass@{}/photo.png", image.addr);

        let refused = fetch_image_cached(&url)
            .await
            .expect_err("credentials must be refused");
        assert!(
            refused.message.contains("credentials"),
            "the refusal names the credentials rule: {refused}"
        );
        assert_eq!(image.served.load(Ordering::SeqCst), 0);
    }

    /// expect: A response that is not an image is refused before anything
    /// is cached.
    #[tokio::test]
    async fn a_non_image_response_is_refused_and_not_cached() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let image = ServedImage::start("text/html", b"<p>not an image</p>".to_vec());
        let url = image.url("page");

        let refused = fetch_image_cached(&url)
            .await
            .expect_err("a non-image response must be refused");
        assert!(
            refused.message.contains("image/"),
            "the refusal names the image rule: {refused}"
        );
        let cache_dir = image_cache_dir().expect("cache dir");
        assert_eq!(
            std::fs::read_dir(&cache_dir)
                .expect("read the cache dir")
                .count(),
            0,
            "a refused response leaves no cache entry"
        );
    }

    /// expect: A declared size over the cap is refused by the download
    /// bound, before the body is read.
    #[tokio::test]
    async fn an_oversized_image_is_refused() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());

        // A fixture that declares more than the cap: the client refuses at
        // the content-length check, so no body is read and its size does
        // not matter.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind fixture");
        let addr = listener.local_addr().expect("fixture address");
        let thread = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0_u8; 512];
            let _ = stream.read(&mut buffer);
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    MAX_IMAGE_BYTES + 1
                )
                .as_bytes(),
            );
        });
        let url = format!("http://{addr}/big.png");

        let refused = fetch_image_cached(&url)
            .await
            .expect_err("an oversized image must be refused");
        assert!(
            refused.message.contains("exceeds"),
            "the refusal names the cap: {refused}"
        );
        let _ = thread.join();
    }

    /// expect: A cache entry whose bytes changed under its name is
    /// refetched — the hash in the file name is the entry's integrity, not
    /// a decoration.
    #[tokio::test]
    async fn a_corrupted_cache_entry_is_refetched() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let image = ServedImage::start("image/png", png_bytes());
        let url = image.url("photo.png");

        let first = fetch_image_cached(&url).await.expect("the first fetch");
        std::fs::write(&first.path, b"corrupted").expect("corrupt the cached image");

        let healed = fetch_image_cached(&url).await.expect("the healing fetch");
        assert!(
            !healed.cached,
            "a corrupted entry is a miss, not a served image"
        );
        assert_eq!(healed.path, first.path);
        assert_eq!(
            std::fs::read(&first.path).expect("the refetched image"),
            png_bytes()
        );
    }

    #[tokio::test]
    async fn media_fetch_image_public_seam_refuses_blank_url_and_returns_envelope() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        let server = crate::tools::gallery::tests::research_server();

        let blank = server
            .media_fetch_image(Parameters(MediaFetchImageRequest {
                url: "   ".to_string(),
            }))
            .await
            .expect_err("blank url must be refused");
        assert_eq!(blank.kind, hkask_types::McpErrorKind::InvalidArgument);

        let image = ServedImage::start("image/png", png_bytes());
        let url = image.url("seam.png");
        let raw = server
            .media_fetch_image(Parameters(MediaFetchImageRequest {
                url: format!("  {url}  "),
            }))
            .await
            .expect("public seam fetch succeeds");
        let envelope: serde_json::Value = serde_json::from_str(&raw).expect("valid json envelope");
        let body = envelope.get("content").unwrap_or(&envelope);
        assert_eq!(body["url"], url);
        assert_eq!(body["content_type"], "image/png");
        assert_eq!(body["cached"], false);
        assert_eq!(body["bytes"], png_bytes().len() as u64);
    }

    fn hex_name(byte: char) -> String {
        std::iter::repeat(byte).take(64).collect()
    }

    fn write_aged(path: &Path, bytes: &[u8], mtime: std::time::SystemTime) {
        std::fs::write(path, bytes).expect("write cache fixture");
        let file = std::fs::File::options()
            .write(true)
            .open(path)
            .expect("open cache fixture");
        file.set_modified(mtime).expect("set cache fixture mtime");
    }

    fn write_sidecar(
        dir: &Path,
        url_key: &str,
        content_sha256: &str,
        content_type: &str,
        mtime: std::time::SystemTime,
    ) -> PathBuf {
        let path = dir.join(format!("{url_key}.json"));
        let meta = CacheMeta {
            content_sha256: content_sha256.to_string(),
            content_type: content_type.to_string(),
        };
        write_aged(
            &path,
            serde_json::to_string(&meta)
                .expect("sidecar json")
                .as_bytes(),
            mtime,
        );
        path
    }

    /// expect: an expired URL sidecar and the content only it referenced are
    /// removed together; the cache does not keep orphans.
    #[test]
    fn prune_removes_an_expired_sidecar_and_its_orphaned_content() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(40 * 86_400);
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let content = hex_name('c');
        let content_path = dir.path().join(format!("{content}.png"));
        write_aged(&content_path, b"old image", old);
        let sidecar = write_sidecar(dir.path(), &hex_name('a'), &content, "image/png", old);

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.sidecars_removed, 1);
        assert_eq!(outcome.content_removed, 1);
        assert!(!sidecar.exists());
        assert!(!content_path.exists());
    }

    /// expect: fresh entries and files the cache does not own survive a
    /// sweep; retention never deletes unrelated directory content.
    #[test]
    fn prune_keeps_recent_entries_and_unrelated_files() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let content = hex_name('c');
        let content_path = dir.path().join(format!("{content}.png"));
        write_aged(&content_path, b"fresh image", now);
        let sidecar = write_sidecar(dir.path(), &hex_name('a'), &content, "image/png", now);
        let unrelated = dir.path().join("operator-notes.txt");
        write_aged(
            &unrelated,
            b"keep me",
            now - std::time::Duration::from_secs(400 * 86_400),
        );

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.sidecars_removed, 0);
        assert_eq!(outcome.content_removed, 0);
        assert!(sidecar.exists());
        assert!(content_path.exists());
        assert!(unrelated.exists());
    }

    /// expect: content is shared by URL sidecars. Removing one expired URL
    /// must not delete bytes a fresh URL still references.
    #[test]
    fn prune_keeps_content_referenced_by_a_fresh_sidecar() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(40 * 86_400);
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let content = hex_name('c');
        let content_path = dir.path().join(format!("{content}.png"));
        write_aged(&content_path, b"shared image", old);
        let expired = write_sidecar(dir.path(), &hex_name('a'), &content, "image/png", old);
        let fresh = write_sidecar(dir.path(), &hex_name('b'), &content, "image/png", now);

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.sidecars_removed, 1);
        assert_eq!(outcome.content_removed, 0);
        assert!(!expired.exists());
        assert!(fresh.exists());
        assert!(content_path.exists(), "a fresh sidecar still references it");
    }

    /// expect: a surviving sidecar that cannot be parsed has unknown
    /// references; content removal stops rather than risking a live image.
    #[test]
    fn prune_leaves_content_when_a_surviving_sidecar_is_unreadable() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(40 * 86_400);
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let orphan = dir.path().join(format!("{}.png", hex_name('e')));
        write_aged(&orphan, b"old orphan", old);
        let unreadable = dir.path().join(format!("{}.json", hex_name('d')));
        write_aged(&unreadable, b"{not json", now);

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.content_removed, 0);
        assert!(orphan.exists(), "an unknown reference set fails closed");
        assert!(unreadable.exists());
    }

    /// expect: a fresh content file whose sidecar has not been written yet
    /// (or was lost) is not deleted; only aged orphans are collected.
    #[test]
    fn prune_collects_only_aged_orphan_content() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(40 * 86_400);
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let fresh = dir.path().join(format!("{}.png", hex_name('f')));
        write_aged(&fresh, b"in-flight write", now);
        let aged = dir.path().join(format!("{}.png", hex_name('e')));
        write_aged(&aged, b"crash orphan", old);

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.content_removed, 1);
        assert!(fresh.exists());
        assert!(!aged.exists());
    }

    #[cfg(unix)]
    #[test]
    fn prune_does_not_follow_symlinks() {
        let dir = tempfile::tempdir().expect("cache dir");
        let now = std::time::SystemTime::now();
        let old = now - std::time::Duration::from_secs(40 * 86_400);
        let max_age = std::time::Duration::from_secs(30 * 86_400);
        let target = dir.path().join("target.txt");
        write_aged(&target, b"outside the cache", old);
        let link = dir.path().join(format!("{}.json", hex_name('a')));
        std::os::unix::fs::symlink(&target, &link).expect("symlink");

        let outcome = prune_image_cache(dir.path(), max_age, now).expect("prune");

        assert_eq!(outcome.sidecars_removed, 0);
        assert!(link.exists(), "a symlink is not a cache entry");
        assert_eq!(
            std::fs::read(&target).expect("target"),
            b"outside the cache",
            "retention never follows a symlink"
        );
    }

    #[test]
    fn zero_retention_days_disables_age_eviction() {
        assert_eq!(retention_max_age(0), None);
        assert_eq!(
            retention_max_age(30),
            Some(std::time::Duration::from_secs(30 * 86_400))
        );
    }

    /// expect: the fetch path sweeps before lookup. An expired URL is a miss,
    /// contacts the network again, and does not serve stale bytes.
    #[tokio::test]
    async fn an_expired_entry_is_refetched_instead_of_served_from_cache() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        reset_cache_prune_guard();
        let image = ServedImage::start("image/png", png_bytes());
        let url = image.url("photo.png");

        let first = fetch_image_cached_with_retention(&url, 30)
            .await
            .expect("the first fetch");
        assert!(!first.cached);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
        for entry in std::fs::read_dir(image_cache_dir().expect("cache dir")).expect("read cache") {
            let path = entry.expect("entry").path();
            write_aged(&path, &std::fs::read(&path).expect("read entry"), old);
        }
        reset_cache_prune_guard();

        let second = fetch_image_cached_with_retention(&url, 30)
            .await
            .expect("the retention fetch");

        assert!(!second.cached, "an expired entry is a miss, not a hit");
        assert_eq!(image.served.load(Ordering::SeqCst), 2);
        let files: Vec<_> = std::fs::read_dir(image_cache_dir().expect("cache dir"))
            .expect("read the cache dir")
            .collect();
        assert_eq!(files.len(), 2, "one image file and one fresh sidecar");
    }

    /// expect: zero disables eviction; the aged entry stays a cache hit and
    /// no network contact occurs.
    #[tokio::test]
    async fn zero_retention_keeps_the_cache_and_serves_a_hit() {
        let _lock = crate::ARTIFACTS_ENV_LOCK.lock().await;
        let artifacts = tempfile::tempdir().expect("artifacts dir");
        let _env = ArtifactsEnvGuard::set(artifacts.path());
        reset_cache_prune_guard();
        let image = ServedImage::start("image/png", png_bytes());
        let url = image.url("photo.png");

        let first = fetch_image_cached_with_retention(&url, 30)
            .await
            .expect("the first fetch");
        assert!(!first.cached);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
        for entry in std::fs::read_dir(image_cache_dir().expect("cache dir")).expect("read cache") {
            let path = entry.expect("entry").path();
            write_aged(&path, &std::fs::read(&path).expect("read entry"), old);
        }
        reset_cache_prune_guard();

        let second = fetch_image_cached_with_retention(&url, 0)
            .await
            .expect("the retention-disabled fetch");

        assert!(second.cached, "zero keeps the entry as a hit");
        assert_eq!(image.served.load(Ordering::SeqCst), 1);
    }
}
