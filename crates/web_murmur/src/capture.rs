use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use futures::AsyncReadExt as _;
use gpui::{App, ClipboardEntry, Entity, Window};
use hkask_types::agent_paths::resolve_artifacts_dir;
use hkask_types::net_guard;
use html_to_markdown::murmur::{MurmurPolicy, escape_murmur_text, project_html};
use http_client::{AsyncBody, HttpClientWithUrl};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag};
use url::Url;
use uuid::Uuid;
use web_wire::{CaptureSource, Provenance, ShareEnvelope, ShareKind, TrustTier};
use workspace::Workspace;

use crate::preview;

const MAX_HTML_BYTES: usize = 5 * 1024 * 1024;
const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_IMAGES: usize = 4;

#[derive(Debug, Clone)]
pub enum CaptureInput {
    Url(String),
    Html(String),
    Text(String),
    Image { bytes: Vec<u8> },
}

/// Read the clipboard and open the Murmur preview. The clipboard is read
/// only on this explicit user gesture.
pub fn murmur_clipboard(workspace: Entity<Workspace>, window: &mut Window, cx: &mut App) {
    let Some(input) = classify_clipboard(cx) else {
        workspace.update(cx, |workspace, cx| {
            workspace.show_error("the clipboard is empty", cx);
        });
        return;
    };
    let http_client = workspace.read(cx).client().http_client();
    workspace.update(cx, |_workspace, cx| {
        cx.spawn_in(window, async move |workspace, cx| {
            let result = capture(input, http_client).await;
            workspace
                .update_in(cx, |workspace, window, cx| match result {
                    Ok(envelope) => preview::open(workspace, envelope, window, cx),
                    Err(error) => workspace.show_error(error, cx),
                })
                .ok();
        })
        .detach();
    });
}

pub fn classify_clipboard(cx: &App) -> Option<CaptureInput> {
    let item = cx.read_from_clipboard()?;
    for entry in item.entries() {
        if let ClipboardEntry::Image(image) = entry {
            return Some(CaptureInput::Image {
                bytes: image.bytes.clone(),
            });
        }
    }
    let text = item.text()?;
    Some(classify_clipboard_text(&text))
}

pub fn classify_clipboard_text(text: &str) -> CaptureInput {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return CaptureInput::Text(String::new());
    }
    if !trimmed.chars().any(char::is_whitespace)
        && let Ok(url) = Url::parse(trimmed)
        && matches!(url.scheme(), "http" | "https")
    {
        return CaptureInput::Url(trimmed.to_owned());
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "<html", "<body", "<p", "<div", "<span", "<a ", "<img", "<table",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return CaptureInput::Html(trimmed.to_owned());
    }
    CaptureInput::Text(trimmed.to_owned())
}

pub async fn capture(
    input: CaptureInput,
    http_client: Arc<HttpClientWithUrl>,
) -> Result<ShareEnvelope> {
    let artifacts = resolve_artifacts_dir().join("murmur");
    std::fs::create_dir_all(&artifacts)
        .with_context(|| format!("creating {}", artifacts.display()))?;

    match input {
        CaptureInput::Url(url) => {
            let (html, final_url) = fetch_html(&http_client, &url).await?;
            let policy = MurmurPolicy {
                max_images: MAX_IMAGES,
                base_url: Url::parse(&final_url).ok(),
                ..MurmurPolicy::default()
            };
            let mut projection = project_html(&html, &policy)?;
            localize_images(&mut projection, &http_client, &artifacts).await;
            let title = title_from_url(&final_url);
            validate_projection_markdown(&projection.markdown, &artifacts)?;
            Ok(ShareEnvelope::new(
                ShareKind::Page,
                TrustTier::UntrustedExternal,
                Some(final_url.clone()),
                title,
                projection.markdown,
                projection.warnings,
                Provenance {
                    capture: CaptureSource::Url,
                    origin: origin_of(&final_url),
                    user_gesture: true,
                },
            ))
        }
        CaptureInput::Html(html) => {
            let policy = MurmurPolicy {
                max_images: MAX_IMAGES,
                ..MurmurPolicy::default()
            };
            let mut projection = project_html(&html, &policy)?;
            localize_images(&mut projection, &http_client, &artifacts).await;
            validate_projection_markdown(&projection.markdown, &artifacts)?;
            Ok(ShareEnvelope::new(
                ShareKind::Page,
                TrustTier::UntrustedExternal,
                None,
                None,
                projection.markdown,
                projection.warnings,
                Provenance {
                    capture: CaptureSource::Clipboard,
                    origin: None,
                    user_gesture: true,
                },
            ))
        }
        CaptureInput::Text(text) => {
            let markdown = escape_murmur_text(&text);
            Ok(ShareEnvelope::new(
                ShareKind::Clipboard,
                TrustTier::UntrustedExternal,
                None,
                None,
                markdown,
                Vec::new(),
                Provenance {
                    capture: CaptureSource::Clipboard,
                    origin: None,
                    user_gesture: true,
                },
            ))
        }
        CaptureInput::Image { bytes } => {
            let path = save_image(&bytes, &artifacts)?;
            let markdown = format!("![clipboard image]({})", path.display());
            Ok(ShareEnvelope::new(
                ShareKind::Image,
                TrustTier::UntrustedExternal,
                None,
                None,
                markdown,
                Vec::new(),
                Provenance {
                    capture: CaptureSource::Clipboard,
                    origin: None,
                    user_gesture: true,
                },
            ))
        }
    }
}

async fn fetch_html(http_client: &HttpClientWithUrl, url: &str) -> Result<(String, String)> {
    let (bytes, content_type, final_url) =
        fetch_with_validated_redirects(http_client, url, false, MAX_HTML_BYTES).await?;
    if content_type.contains("text/plain") {
        // Treat plain text as a preformatted block. Escaping HTML first keeps
        // the parser from interpreting it; the code handler then emits one
        // fenced block without a second escaping pass.
        let text = String::from_utf8_lossy(&bytes);
        let escaped = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        return Ok((format!("<pre>{escaped}</pre>"), final_url));
    }
    if !content_type.is_empty()
        && !content_type.contains("text/html")
        && !content_type.contains("application/xhtml")
    {
        bail!("unsupported content type: {content_type}");
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), final_url))
}

/// Fetch with redirects handled manually so every hop is re-validated. The
/// HTTP client's automatic redirect following would let a public URL redirect
/// to a loopback or private address.
async fn fetch_with_validated_redirects(
    http_client: &HttpClientWithUrl,
    url: &str,
    https_only: bool,
    max_bytes: usize,
) -> Result<(Vec<u8>, String, String)> {
    let mut current = validate_public_url(url, https_only)?;
    for _ in 0..5 {
        let mut response = http_client
            .get(current.as_str(), AsyncBody::default(), false)
            .await?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| anyhow::anyhow!("redirect without a Location header"))?;
            let next = current.join(location)?;
            current = validate_public_url(next.as_str(), https_only)?;
            continue;
        }
        if !response.status().is_success() {
            bail!("fetching {current} returned {}", response.status());
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut bytes = Vec::new();
        response
            .body_mut()
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > max_bytes {
            bail!("response exceeds the {max_bytes} byte limit");
        }
        return Ok((bytes, content_type, current.to_string()));
    }
    bail!("too many redirects")
}

async fn localize_images(
    projection: &mut html_to_markdown::murmur::MurmurProjection,
    http_client: &HttpClientWithUrl,
    artifacts: &Path,
) {
    for image in projection.images.clone() {
        let replacement = match fetch_image(http_client, &image.source_url).await {
            Ok(bytes) => match save_image(&bytes, artifacts) {
                Ok(path) => format!("![{}]({})", escape_image_alt(&image.alt), path.display()),
                Err(error) => {
                    projection.warnings.push(format!(
                        "image {} could not be saved: {error}",
                        image.source_url
                    ));
                    escape_murmur_text(&image.alt)
                }
            },
            Err(error) => {
                projection
                    .warnings
                    .push(format!("image {} omitted: {error}", image.source_url));
                escape_murmur_text(&image.alt)
            }
        };
        projection.markdown = projection.markdown.replace(&image.token, &replacement);
    }
}

async fn fetch_image(http_client: &HttpClientWithUrl, url: &str) -> Result<Vec<u8>> {
    let (bytes, _content_type, _final_url) =
        fetch_with_validated_redirects(http_client, url, true, MAX_IMAGE_BYTES).await?;
    Ok(bytes)
}

fn save_image(bytes: &[u8], artifacts: &Path) -> Result<PathBuf> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("guessing image format")?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().context("decoding image")?.to_rgba8();
    let path = artifacts.join(format!("{}.png", Uuid::new_v4()));
    image
        .save_with_format(&path, image::ImageFormat::Png)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

fn validate_public_url(raw: &str, https_only: bool) -> Result<Url> {
    let url = Url::parse(raw)?;
    if https_only {
        if url.scheme() != "https" {
            bail!("only https URLs are allowed here");
        }
    } else if !matches!(url.scheme(), "http" | "https") {
        bail!("only http and https URLs are allowed");
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("URLs with embedded credentials are not allowed");
    }
    let host = url
        .host()
        .ok_or_else(|| anyhow::anyhow!("URL has no host"))?;
    if !net_guard::is_public_host(host) {
        bail!("URL targets a non-public address");
    }
    Ok(url)
}

fn validate_projection_markdown(markdown: &str, artifacts: &Path) -> Result<()> {
    for event in Parser::new_ext(markdown, Options::all()) {
        match event {
            Event::Html(_) | Event::InlineHtml(_) => {
                bail!("murmur output contains raw HTML")
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let path = Path::new(dest_url.as_ref());
                if !path.is_absolute() || !path.starts_with(artifacts) {
                    bail!("murmur output references a non-local image: {dest_url}");
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let url = Url::parse(&dest_url)?;
                if !matches!(url.scheme(), "http" | "https") {
                    bail!("murmur output contains an unsafe link");
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                if let CodeBlockKind::Fenced(info) = kind
                    && !info.is_empty()
                {
                    bail!("murmur output contains an unexpected fenced code block");
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn escape_image_alt(alt: &str) -> String {
    alt.replace(['\n', '\r'], " ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
        .replace('!', "\\!")
}

fn title_from_url(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
}

fn origin_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    Some(format!("{}://{}", url.scheme(), url.host_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_url_html_and_text() {
        assert!(matches!(
            classify_clipboard_text("https://example.com/a"),
            CaptureInput::Url(_)
        ));
        assert!(matches!(
            classify_clipboard_text("<html><body><p>x</p></body></html>"),
            CaptureInput::Html(_)
        ));
        assert!(matches!(
            classify_clipboard_text("just a note"),
            CaptureInput::Text(_)
        ));
    }

    #[test]
    fn rejects_local_and_credentialed_urls() {
        assert!(validate_public_url("https://localhost/x", true).is_err());
        assert!(validate_public_url("https://127.0.0.1/x", true).is_err());
        assert!(validate_public_url("https://user:pass@example.com/x", true).is_err());
        assert!(validate_public_url("http://example.com/x", true).is_err());
        assert!(validate_public_url("https://intranet/x", true).is_err());
        assert!(validate_public_url("https://printer.local/x", true).is_err());
        assert!(validate_public_url("https://service.home.arpa/x", true).is_err());
        assert!(validate_public_url("https://example.com/x", true).is_ok());
    }

    #[test]
    fn projection_validation_rejects_remote_images_and_fences() {
        let artifacts = Path::new("/tmp/murmur-test");
        assert!(
            validate_projection_markdown("![x](https://tracker.example/x.png)", artifacts).is_err()
        );
        assert!(validate_projection_markdown("```media\n{}\n```", artifacts).is_err());
        assert!(validate_projection_markdown("```\ncode\n```", artifacts).is_ok());
        assert!(validate_projection_markdown("plain **text**", artifacts).is_ok());
    }
}
