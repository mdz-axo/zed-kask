use super::{WebError, WebExtractProvider};
use crate::research::page_text::{PARSE_BUDGET, page_text};
use crate::research::types::*;
use async_trait::async_trait;
use std::sync::Arc;
use std::time::Duration;

use hkask_mcp_server::server::{McpToolError, validate_tool_url_literal};

/// Redirect hops raw fetch will follow before surfacing an error. Matches the
/// reqwest default (`redirect::Policy::limited(10)`); a custom policy must
/// enforce its own bound, the fork does not add one for custom closures.
const MAX_REDIRECTS: usize = 10;

pub(crate) struct RawFetchProvider {
    client: reqwest::Client,
    /// Largest response body read, in bytes: the server-wide read cap
    /// (`resolve_max_read_bytes`: 32 MiB, or `HKASK_MCP_MAX_READ_BYTES`).
    max_body_bytes: u64,
    /// Per-provider extraction concurrency bulkhead (bounds concurrent 32 MiB
    /// fetches, `pdftotext` subprocesses, and HTML parses without coupling
    /// independent instances or parallel tests).
    semaphore: Arc<tokio::sync::Semaphore>,
}

/// Build the validated fetch HTTP client — the RawFetch transport.
///
/// Unlike the provider-API client (`provider_http_client`), every connection
/// this client makes is gated at the transport itself:
/// - a custom redirect policy re-runs the strict literal destination checks
///   on every redirect hop and bounds hop count and cycles;
/// - a validating DNS resolver rejects any resolution that lands on a
///   loopback/private/unspecified address, at the exact moment of connection
///   (a hostname cannot re-bind between validation and connect);
/// - proxies are disabled, so the connected destination is always the
///   validated one (a proxy would connect on our behalf and silently bypass
///   the gate).
///
/// Callers using this client for user-supplied URLs validate the initial URL
/// upstream (tool layer + pool boundary); this client is the inner, per-hop
/// and per-connection gate. Third-party provider APIs (Tavily/Exa/SerpAPI)
/// fetch target URLs server-side from their own network position; that fetch
/// is not this transport and is not gated here.
pub(crate) fn validated_fetch_client() -> Result<reqwest::Client, WebError> {
    warn_if_proxy_configured();
    reqwest::Client::builder()
        .user_agent(format!("hkask-mcp-web/{SERVER_VERSION}"))
        .connect_timeout(Duration::from_secs(super::DEFAULT_CONNECT_TIMEOUT_SECS))
        .timeout(Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS))
        .redirect_policy(reqwest::redirect::Policy::custom(redirect_policy))
        .dns_resolver(Arc::new(
            hkask_mcp_server::http_guard::ValidatingDnsResolver::strict(),
        ))
        .no_proxy()
        .build()
        .map_err(|e| WebError::ProviderError(format!("failed to build HTTP client: {e}")))
}

/// Raw fetches deliberately bypass proxy configuration: a proxy would connect
/// on our behalf, so the validated destination could not be the connected one.
/// The bypass is surfaced so a proxied environment is visible, not silent;
/// provider-API clients keep their own (unchanged) proxy support.
fn warn_if_proxy_configured() {
    const PROXY_ENV_VARS: [&str; 6] = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
    ];
    let configured: Vec<&str> = PROXY_ENV_VARS
        .into_iter()
        .filter(|name| std::env::var_os(name).is_some())
        .collect();
    if !configured.is_empty() {
        tracing::warn!(
            target: "hkask.web",
            proxies = ?configured,
            "validated fetch client ignores proxy environment variables: a proxied destination cannot be validated, so gated fetches connect directly; provider APIs keep their own proxy support"
        );
    }
}

/// Per-redirect-hop policy: bound the chain, refuse cycles, and re-run the
/// strict literal checks on the next destination before any request to it.
/// DNS-named redirect targets are re-validated at connect time by
/// `ValidatingDnsResolver`.
fn redirect_policy(attempt: reqwest::redirect::Attempt) -> reqwest::redirect::Action {
    match check_redirect_target(attempt.url(), attempt.previous()) {
        Ok(()) => attempt.follow(),
        Err(reason) => attempt.error(reason),
    }
}

/// The redirect decision for one hop, extracted so it is testable without
/// reqwest's `Attempt` (which cannot be constructed outside the crate).
/// `previous` holds the already-visited URLs of this chain, target excluded.
fn check_redirect_target(
    target: &reqwest::Url,
    previous: &[reqwest::Url],
) -> Result<(), RedirectPolicyError> {
    if previous.len() >= MAX_REDIRECTS {
        return Err(RedirectPolicyError::TooManyRedirects(MAX_REDIRECTS));
    }
    if previous.contains(target) {
        return Err(RedirectPolicyError::Loop(target.clone()));
    }
    if let Err(error) = validate_tool_url_literal(target.as_str()) {
        return Err(RedirectPolicyError::Rejected(target.clone(), error));
    }
    Ok(())
}

/// Per-hop redirect policy refusals: the chain bound, a cycle back to a
/// visited URL, or a target that fails the strict literal checks. Feeds
/// reqwest's `Attempt::error`, so it implements `std::error::Error`.
#[derive(Debug, thiserror::Error)]
enum RedirectPolicyError {
    #[error("too many redirects (limit {0})")]
    TooManyRedirects(usize),
    #[error("redirect loop back to {0}")]
    Loop(reqwest::Url),
    #[error("redirect to {0} rejected: {1}")]
    Rejected(reqwest::Url, #[source] McpToolError),
}

impl RawFetchProvider {
    pub fn new() -> Result<Self, WebError> {
        Ok(Self {
            client: validated_fetch_client()?,
            max_body_bytes: hkask_mcp_server::server::resolve_max_read_bytes(),
            semaphore: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_EXTRACTS)),
        })
    }
}

/// Read a response body, refusing one larger than `cap` bytes.
///
/// The body used to be read whole, bounded only by the 30-second request
/// timeout, for any URL a caller names. A declared length over the cap is
/// refused before reading; an undeclared or understated one is refused as
/// soon as the bytes received pass the cap.
async fn read_body_capped(response: reqwest::Response, cap: u64) -> Result<Vec<u8>, WebError> {
    let too_large = || {
        WebError::ProviderError(format!(
            "RawFetch refused the response: its body is larger than the {cap}-byte read cap"
        ))
    };
    let max_bytes = usize::try_from(cap).unwrap_or(usize::MAX);
    hkask_mcp_server::http_guard::read_response_bytes_bounded(response, max_bytes)
        .await
        .map_err(|error| match error {
            hkask_mcp_server::http_guard::BoundedReadError::ContentLengthExceeded { .. }
            | hkask_mcp_server::http_guard::BoundedReadError::BodyExceeded { .. } => too_large(),
            hkask_mcp_server::http_guard::BoundedReadError::ReadFailed(error) => {
                WebError::ProviderError(format!("RawFetch read error: {error}"))
            }
        })
}

/// Decode a body to text: by the `charset` of its Content-Type when that
/// names a known encoding, otherwise as UTF-8; a byte-order mark wins over
/// both, and malformed sequences become U+FFFD. The same rule
/// `reqwest::Response::text` applies.
fn decode_body(bytes: &[u8], content_type: Option<&str>) -> String {
    let encoding = content_type
        .and_then(|value| {
            value.split(';').skip(1).find_map(|parameter| {
                let (name, label) = parameter.split_once('=')?;
                name.trim()
                    .eq_ignore_ascii_case("charset")
                    .then(|| label.trim().trim_matches('"'))
            })
        })
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

/// Metadata key naming what the returned text was taken from. RawFetch
/// sets it on every extraction.
pub(crate) const EXTRACTED_FROM: &str = "extracted_from";
/// The text of an HTML page. A short result can mean the page needs
/// script to render.
pub(crate) const FROM_HTML: &str = "html";
/// The whole text layer of a PDF.
pub(crate) const FROM_PDF_TEXT_LAYER: &str = "pdf_text_layer";
/// A non-HTML text body, returned unchanged.
pub(crate) const FROM_BODY_AS_SERVED: &str = "body_as_served";

/// Whether an extraction is the complete text of what was fetched, however
/// short: a PDF text layer or a body returned as served. A short HTML
/// extraction is not known to be complete.
pub(crate) fn extraction_is_complete(metadata: Option<&serde_json::Value>) -> bool {
    metadata
        .and_then(|metadata| metadata.get(EXTRACTED_FROM))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|from| matches!(from, FROM_PDF_TEXT_LAYER | FROM_BODY_AS_SERVED))
}

/// How a fetched body is turned into text.
#[derive(Debug, PartialEq, Eq)]
enum BodyKind {
    Html,
    Text,
    NotText,
}

/// Classify a body by its declared media type. With no declared type, a
/// body that begins with `<` is read as HTML and anything else as text.
/// A declared image, audio, video or font type is refused: its bytes went
/// through a lossy text decode and are not content. Every other declared
/// type is returned as served (JSON, XML, plain text, source files, and
/// text served under a generic binary type).
fn body_kind(media_type: Option<&str>, body: &str) -> BodyKind {
    match media_type {
        Some("text/html" | "application/xhtml+xml") => BodyKind::Html,
        Some(mime)
            if ["image/", "audio/", "video/", "font/"]
                .iter()
                .any(|prefix| mime.starts_with(prefix))
                || matches!(
                    mime,
                    "application/zip"
                        | "application/gzip"
                        | "application/x-gzip"
                        | "application/x-tar"
                        | "application/x-bzip2"
                        | "application/x-xz"
                        | "application/x-7z-compressed"
                        | "application/x-rar-compressed"
                        | "application/wasm"
                        | "application/msword"
                        | "application/vnd.ms-excel"
                        | "application/vnd.ms-powerpoint"
                        | "application/x-executable"
                        | "application/x-elf"
                        | "application/x-mach-binary"
                )
                || mime.starts_with("application/vnd.openxmlformats-") =>
        {
            BodyKind::NotText
        }
        Some(_) => BodyKind::Text,
        None if body.trim_start().starts_with('<') => BodyKind::Html,
        None => BodyKind::Text,
    }
}

/// Wall-clock bound for one `pdftotext` subprocess invocation, matching
/// `hkask-mcp-corpus`'s `PDF_TOOL_TIMEOUT`.
const PDF_TOOL_TIMEOUT: Duration = Duration::from_secs(120);

/// Maximum UTF-8 stdout bytes accepted from `pdftotext - -` before truncating.
const PDF_MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

/// Maximum stderr bytes retained for diagnostics on a `pdftotext` failure.
const PDF_MAX_STDERR_BYTES: usize = 16 * 1024;

/// Run `pdftotext - -` on in-memory PDF bytes under a wall-clock timeout and
/// stdout byte cap.
async fn run_pdftotext_bytes(
    binary: &str,
    bytes: &[u8],
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<(String, bool), WebError> {
    run_pdf_command_bytes(binary, &["-", "-"], bytes, timeout, max_output_bytes).await
}

/// Inner bounded subprocess runner used by [`run_pdftotext_bytes`].
///
/// Uses `kill_on_drop(true)` so a timeout reaps the child rather than leaking
/// it, and pumps stdin/stdout/stderr concurrently to avoid pipe deadlocks on
/// multi-megabyte PDFs. Returns `(text, truncated)`.
async fn run_pdf_command_bytes(
    binary: &str,
    args: &[&str],
    bytes: &[u8],
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<(String, bool), WebError> {
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut command = tokio::process::Command::new(binary);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = command.spawn().map_err(|e| {
        WebError::ProviderUnavailable(format!(
            "PDF text extraction unavailable ({binary} failed to spawn; install poppler-utils): {e}"
        ))
    })?;

    let mut stdin = child.stdin.take().ok_or_else(|| {
        WebError::ProviderError(format!(
            "PDF text extraction failed: {binary} stdin unavailable"
        ))
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        WebError::ProviderError(format!(
            "PDF text extraction failed: {binary} stdout unavailable"
        ))
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        WebError::ProviderError(format!(
            "PDF text extraction failed: {binary} stderr unavailable"
        ))
    })?;

    let run = async {
        let write_stdin = async move {
            let result = stdin.write_all(bytes).await;
            let _ = stdin.shutdown().await;
            drop(stdin);
            match result {
                Ok(()) => Ok(()),
                // pdftotext can exit early on malformed input before draining stdin.
                Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                Err(e) => Err(e),
            }
        };
        let read_stdout = async move {
            let mut out = Vec::new();
            let mut reader = stdout;
            (&mut reader)
                .take(max_output_bytes.saturating_add(1) as u64)
                .read_to_end(&mut out)
                .await?;
            // Drain any remaining stdout into sink so the child exits cleanly
            // instead of dying with SIGPIPE when output exceeds cap + PIPE_BUF.
            let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
            Ok::<Vec<u8>, std::io::Error>(out)
        };
        let read_stderr = async move {
            let mut err = Vec::new();
            let mut reader = stderr;
            (&mut reader)
                .take(PDF_MAX_STDERR_BYTES as u64)
                .read_to_end(&mut err)
                .await?;
            let _ = tokio::io::copy(&mut reader, &mut tokio::io::sink()).await;
            Ok::<Vec<u8>, std::io::Error>(err)
        };

        let (stdin_res, stdout_res, stderr_res) =
            tokio::join!(write_stdin, read_stdout, read_stderr);
        let status = child.wait().await?;
        Ok::<_, std::io::Error>((stdin_res, stdout_res?, stderr_res?, status))
    };

    let (stdin_res, mut stdout_bytes, stderr_bytes, status) =
        match tokio::time::timeout(timeout, run).await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(e)) => {
                return Err(WebError::ProviderError(format!(
                    "PDF text extraction failed: {e}"
                )));
            }
            Err(_) => {
                return Err(WebError::ProviderUnavailable(format!(
                    "PDF text extraction timed out after {}s",
                    timeout.as_secs()
                )));
            }
        };

    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        let detail = if stderr_text.is_empty() {
            format!("exited with {status}")
        } else {
            stderr_text
        };
        return Err(WebError::ProviderError(format!(
            "PDF text extraction failed: {detail}"
        )));
    }
    if let Err(e) = stdin_res {
        return Err(WebError::ProviderError(format!(
            "PDF text extraction failed writing stdin: {e}"
        )));
    }

    let truncated = stdout_bytes.len() > max_output_bytes;
    if truncated {
        stdout_bytes.truncate(utf8_floor_boundary(&stdout_bytes, max_output_bytes));
    }
    let text = String::from_utf8_lossy(&stdout_bytes).into_owned();
    Ok((text, truncated))
}

/// Largest byte index `<= max_bytes` that does not split a multi-byte UTF-8
/// sequence at the tail of `bytes`.
fn utf8_floor_boundary(bytes: &[u8], max_bytes: usize) -> usize {
    let limit = max_bytes.min(bytes.len());
    // Walk back past any trailing UTF-8 continuation bytes (10xxxxxx).
    let mut idx = limit;
    while idx > 0 && (bytes[idx - 1] & 0xC0) == 0x80 {
        idx -= 1;
    }
    if idx == 0 {
        return 0;
    }
    // Check whether the leading byte at `idx - 1` starts a sequence that fits
    // within `limit`; if not, drop the incomplete leading byte too.
    let lead = bytes[idx - 1];
    let expected_len = if lead < 0x80 {
        1
    } else if lead & 0xE0 == 0xC0 {
        2
    } else if lead & 0xF0 == 0xE0 {
        3
    } else if lead & 0xF8 == 0xF0 {
        4
    } else {
        1
    };
    if (idx - 1) + expected_len <= limit {
        limit
    } else {
        idx - 1
    }
}

/// Extract a PDF's text layer with bounded `pdftotext - -` (Poppler; text layer
/// only, no OCR), matching `hkask-mcp-corpus`'s subprocess contract.
async fn extract_pdf_content(
    final_url: &reqwest::Url,
    bytes: &[u8],
) -> Result<ExtractedContent, WebError> {
    let (text, truncated) =
        run_pdftotext_bytes("pdftotext", bytes, PDF_TOOL_TIMEOUT, PDF_MAX_STDOUT_BYTES).await?;
    // No text layer: a scanned PDF. OCR lives in the corpus server
    // (`corpus_ocr`) — name the route instead of returning an empty
    // "success" (the empty-success defect class this server forbids).
    if text.trim().is_empty() {
        return Err(WebError::ProviderUnavailable(
            "PDF has no text layer (scanned images) — download the file and run it \
             through the corpus server's corpus_ocr pipeline, which handles \
             scanned PDFs"
                .to_string(),
        ));
    }
    let mut metadata = serde_json::json!({ EXTRACTED_FROM: FROM_PDF_TEXT_LAYER });
    if truncated {
        metadata["truncated"] = serde_json::json!(true);
    }
    Ok(ExtractedContent {
        url: final_url.to_string(),
        content: text,
        format: "markdown".to_string(),
        metadata: Some(metadata),
    })
}

const MAX_CONCURRENT_EXTRACTS: usize = 6;
const EXTRACT_BULKHEAD_WAIT: Duration = Duration::from_secs(5);

#[async_trait]
impl WebExtractProvider for RawFetchProvider {
    fn kind(&self) -> &str {
        "rawfetch"
    }

    async fn extract(
        &self,
        url: &str,
        opts: &ExtractOptions,
    ) -> Result<ExtractedContent, WebError> {
        let _extract_permit = tokio::time::timeout(
            EXTRACT_BULKHEAD_WAIT,
            self.semaphore.clone().acquire_owned(),
        )
        .await
        .map_err(|_| {
            WebError::ProviderUnavailable(format!(
                "RawFetch concurrency bulkhead saturated (limit {MAX_CONCURRENT_EXTRACTS}) for {}s",
                EXTRACT_BULKHEAD_WAIT.as_secs()
            ))
        })?
        .map_err(|_| WebError::ProviderUnavailable("RawFetch bulkhead closed".to_string()))?;
        // SSRF validation is at the pool boundary (extract_with_fallback) for
        // the initial URL, and at this transport for every redirect hop and
        // every connect-time DNS resolution — see `raw_fetch_http_client`.
        let resp = self.client.get(url).send().await.map_err(|e| {
            WebError::ProviderUnavailable(format!(
                "RawFetch request failed: {}",
                super::reqwest_error_detail(&e)
            ))
        })?;
        let status = resp.status();
        // Report where the content actually came from: with a permitted
        // (validated) redirect, the final URL is the truthful provenance.
        let final_url = resp.url().clone();
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let media_type = content_type
            .as_deref()
            .and_then(|value| value.split(';').next())
            .map(|mime| mime.trim().to_ascii_lowercase())
            .filter(|mime| !mime.is_empty());
        let bytes = read_body_capped(resp, self.max_body_bytes).await?;
        if !status.is_success() {
            return Err(WebError::ProviderError(format!(
                "RawFetch error {status}: {}",
                hkask_inference::openai_compat::sanitize_error_body(&decode_body(
                    &bytes,
                    content_type.as_deref()
                ))
            )));
        }
        // A PDF by its declared type, or by its first bytes when the origin
        // served it under another type. The bytes are the ones received:
        // before, the second case went through a text decode first.
        if media_type.as_deref() == Some("application/pdf") || bytes.starts_with(b"%PDF-") {
            return extract_pdf_content(&final_url, &bytes).await;
        }
        let body = decode_body(&bytes, content_type.as_deref());
        match body_kind(media_type.as_deref(), &body) {
            BodyKind::Html => {
                let final_url_for_html = final_url.clone();
                let main_content_only = opts.main_content_only;
                let page = tokio::task::spawn_blocking(move || {
                    page_text(&body, Some(&final_url_for_html), main_content_only)
                })
                .await
                .map_err(|e| {
                    WebError::ProviderError(format!("RawFetch HTML parse task failed: {e}"))
                })?
                .map_err(|_| {
                    WebError::ProviderError(format!(
                        "RawFetch could not read the page within {} s: its markup is built \
                         to be slow to parse",
                        PARSE_BUDGET.as_secs()
                    ))
                })?;
                Ok(ExtractedContent {
                    url: final_url.to_string(),
                    content: page.text,
                    format: "markdown".to_string(),
                    metadata: Some({
                        let mut metadata = match page.title {
                            Some(title) => serde_json::json!({
                                EXTRACTED_FROM: FROM_HTML,
                                "title": title,
                            }),
                            None => serde_json::json!({ EXTRACTED_FROM: FROM_HTML }),
                        };
                        if page.truncated {
                            metadata["truncated"] = serde_json::json!(true);
                        }
                        metadata
                    }),
                })
            }
            // Text that is not HTML is returned as served: parsing it as
            // HTML would collapse its lines into one.
            BodyKind::Text => Ok(ExtractedContent {
                url: final_url.to_string(),
                content: body,
                format: "markdown".to_string(),
                metadata: Some(serde_json::json!({ EXTRACTED_FROM: FROM_BODY_AS_SERVED })),
            }),
            BodyKind::NotText => Err(WebError::ProviderError(format!(
                "RawFetch cannot extract text from content type {}",
                media_type.as_deref().unwrap_or("(none)")
            ))),
        }
    }
}

pub(crate) fn truncate_str(s: &str, max_len: usize) -> String {
    if s.len() <= max_len {
        s.to_string()
    } else {
        let mut end = max_len;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    use crate::test_support::http_fixture;

    fn extract_options() -> ExtractOptions {
        ExtractOptions {
            format: "markdown".to_string(),
            main_content_only: true,
            wait_for_ms: 0,
        }
    }

    fn redirect_response(location: &str) -> Arc<Vec<u8>> {
        Arc::new(
            format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .into_bytes(),
        )
    }

    fn content_response(body: &str) -> Arc<Vec<u8>> {
        Arc::new(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    }

    fn typed_response(content_type: &str, body: &str) -> Arc<Vec<u8>> {
        Arc::new(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    }

    /// expect: a fetched HTML page that begins with a doctype yields its
    /// text, its title, and link targets resolved against the fetched URL.
    /// The provider returned an empty string for such a page (measured
    /// 2026-11-12 on a public page: 0 characters).
    #[tokio::test]
    async fn raw_fetch_reads_a_doctype_page() {
        let (url, _) = http_fixture(typed_response(
            "text/html; charset=utf-8",
            "<!doctype html><html><head><title>Example Domains</title>\
             <script>if (1 < 2) { track(); }</script></head><body>\
             <nav><a href=\"/\">Home</a></nav>\
             <main><h1>Example Domains</h1>\
             <p>Reserved for documentation &amp; examples. See <a href=\"/help\">help</a>.</p></main>\
             <footer>Footer text</footer></body></html>",
        ))
        .await;
        let provider = RawFetchProvider::new().expect("provider");
        let extracted = provider
            .extract(&format!("{url}/page"), &extract_options())
            .await
            .expect("extracts");
        assert_eq!(
            extracted.content,
            format!(
                "# Example Domains\n\nReserved for documentation & examples. See [help]({url}/help)."
            )
        );
        assert_eq!(
            extracted.metadata,
            Some(serde_json::json!({"extracted_from": "html", "title": "Example Domains"}))
        );

        // main_content_only=false keeps the navigation and the footer.
        let mut whole = extract_options();
        whole.main_content_only = false;
        let extracted = provider
            .extract(&format!("{url}/page"), &whole)
            .await
            .expect("extracts");
        assert!(extracted.content.contains("Home"), "{}", extracted.content);
        assert!(
            extracted.content.contains("Footer text"),
            "{}",
            extracted.content
        );
    }

    #[tokio::test]
    async fn raw_fetch_marks_parser_truncated_pages() {
        let huge = "x".repeat(crate::research::MAX_EXTRACT_CONTENT_BYTES + 100);
        let (url, _) = http_fixture(typed_response(
            "text/html; charset=utf-8",
            &format!("<html><body><p>{huge}</p></body></html>"),
        ))
        .await;
        let provider = RawFetchProvider::new().expect("provider");
        let extracted = provider
            .extract(&format!("{url}/page"), &extract_options())
            .await
            .expect("extracts");
        assert_eq!(
            extracted
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("truncated"))
                .and_then(|value| value.as_bool()),
            Some(true),
            "the parser cap must be visible in metadata: {:?}",
            extracted.metadata
        );
    }

    /// expect: a body that is text but not HTML is returned as served, line
    /// structure intact; a declared image is refused, not decoded as text.
    #[tokio::test]
    async fn raw_fetch_returns_plain_text_as_served_and_refuses_an_image() {
        let (url, _) = http_fixture(typed_response(
            "text/plain",
            "line one\n  indented <not a tag>\nline three\n",
        ))
        .await;
        let provider = RawFetchProvider::new().expect("provider");
        let extracted = provider
            .extract(&url, &extract_options())
            .await
            .expect("extracts");
        assert_eq!(
            extracted.content,
            "line one\n  indented <not a tag>\nline three\n"
        );
        assert_eq!(
            extracted.metadata,
            Some(serde_json::json!({"extracted_from": "body_as_served"}))
        );

        let (url, _) = http_fixture(typed_response("image/png", "\u{fffd}PNG\r\n")).await;
        let error = provider
            .extract(&url, &extract_options())
            .await
            .expect_err("an image is not text");
        assert!(error.to_string().contains("image/png"), "{error}");
    }

    /// expect: a body larger than the read cap is refused, whether the
    /// origin declares its length or not; a body at the cap is read. The
    /// body used to be read whole.
    #[tokio::test]
    async fn raw_fetch_refuses_a_body_over_the_read_cap() {
        let body = "x".repeat(4096);
        let declared = typed_response("text/plain", &body);
        // No Content-Length: the body ends when the connection closes.
        let undeclared = Arc::new(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\n{body}"
            )
            .into_bytes(),
        );
        let mut provider = RawFetchProvider::new().expect("provider");
        assert_eq!(
            provider.max_body_bytes,
            hkask_mcp_server::server::resolve_max_read_bytes(),
            "the cap is the server-wide read cap"
        );
        provider.max_body_bytes = 4095;
        for response in [declared.clone(), undeclared] {
            let (url, _) = http_fixture(response).await;
            let error = provider
                .extract(&url, &extract_options())
                .await
                .expect_err("over the cap");
            assert!(
                error
                    .to_string()
                    .contains("larger than the 4095-byte read cap"),
                "{error}"
            );
        }
        provider.max_body_bytes = 4096;
        let (url, _) = http_fixture(declared).await;
        let extracted = provider
            .extract(&url, &extract_options())
            .await
            .expect("at the cap");
        assert_eq!(extracted.content.len(), 4096);
    }

    /// expect: a body is decoded by the charset its Content-Type names,
    /// as UTF-8 when it names none or an unknown one, and a byte-order
    /// mark wins.
    #[test]
    fn decode_body_follows_the_declared_charset() {
        let latin1 = [b'c', b'a', b'f', 0xE9];
        assert_eq!(
            decode_body(&latin1, Some("text/html; charset=ISO-8859-1")),
            "café"
        );
        assert_eq!(
            decode_body(&latin1, Some("text/html; Charset=\"windows-1252\"")),
            "café"
        );
        assert_eq!(decode_body("café".as_bytes(), Some("text/html")), "café");
        assert_eq!(decode_body("café".as_bytes(), None), "café");
        assert_eq!(
            decode_body("café".as_bytes(), Some("text/html; charset=no-such")),
            "café"
        );
        assert_eq!(decode_body(&latin1, None), "caf\u{fffd}");
        let mut with_bom = vec![0xEF, 0xBB, 0xBF];
        with_bom.extend_from_slice("café".as_bytes());
        assert_eq!(
            decode_body(&with_bom, Some("text/html; charset=ISO-8859-1")),
            "café"
        );
    }

    /// expect: with no declared type, a body that begins with markup is
    /// read as HTML and anything else as text.
    #[test]
    fn body_kind_follows_the_declared_type_then_the_body() {
        assert_eq!(body_kind(Some("text/html"), "x"), BodyKind::Html);
        assert_eq!(
            body_kind(Some("application/xhtml+xml"), "x"),
            BodyKind::Html
        );
        assert_eq!(body_kind(Some("application/json"), "{}"), BodyKind::Text);
        assert_eq!(body_kind(Some("video/mp4"), "x"), BodyKind::NotText);
        assert_eq!(body_kind(None, "  <html>"), BodyKind::Html);
        assert_eq!(body_kind(None, "plain"), BodyKind::Text);
    }

    /// Build a minimal, structurally valid single-page PDF whose content
    /// stream is `content_stream` — enough for pdftotext's text-layer
    /// extraction (correct xref offsets computed at build time).
    fn minimal_pdf(content_stream: &str) -> Vec<u8> {
        let objects: Vec<String> = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
                .to_string(),
            format!(
                "<< /Length {} >>\nstream\n{content_stream}endstream",
                content_stream.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets: Vec<usize> = Vec::with_capacity(objects.len());
        for (idx, obj) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{obj}\nendobj\n", idx + 1).as_bytes());
        }
        let xref_start = pdf.len();
        pdf.extend_from_slice(format!("xref\n0 {}\n", objects.len() + 1).as_bytes());
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        for offset in &offsets {
            pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_start}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        pdf
    }

    fn pdf_response(pdf: &[u8]) -> Arc<Vec<u8>> {
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            pdf.len()
        )
        .into_bytes();
        response.extend_from_slice(pdf);
        Arc::new(response)
    }

    /// expect: "A PDF's text layer is extracted and returned as Markdown —
    /// never raw PDF bytes, and never the former typed refusal." (Replaces
    /// the 2026-10 refusal pin: RawFetch IS the PDF extraction provider the
    /// old message advertised — the local leg of the extract chain.)
    #[tokio::test]
    async fn raw_fetch_extracts_pdf_text_layer() {
        let pdf = minimal_pdf("BT /F1 12 Tf 72 720 Td (Hello Extracted World) Tj ET\n");
        let (url, _) = http_fixture(pdf_response(&pdf)).await;
        let provider = RawFetchProvider::new().expect("provider");
        let extracted = provider
            .extract(&url, &extract_options())
            .await
            .expect("PDF text layer extracts");
        assert!(
            extracted.content.contains("Hello Extracted World"),
            "content: {}",
            extracted.content
        );
        assert!(!extracted.content.starts_with("%PDF-"));
        // The caller is told the text is the PDF's text layer, which is
        // what keeps a short one from being reported as a failed fetch.
        assert_eq!(
            extracted.metadata,
            Some(serde_json::json!({"extracted_from": "pdf_text_layer"}))
        );
        assert!(extraction_is_complete(extracted.metadata.as_ref()));

        // The same PDF served under a generic binary type is recognised by
        // its first bytes and read from the bytes as received.
        let mut response =
            b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n"
                .to_vec();
        response.extend_from_slice(&pdf);
        let (url, _) = http_fixture(Arc::new(response)).await;
        let extracted = provider
            .extract(&url, &extract_options())
            .await
            .expect("a PDF under a generic type extracts");
        assert!(
            extracted.content.contains("Hello Extracted World"),
            "content: {}",
            extracted.content
        );
        assert!(!extraction_is_complete(Some(
            &serde_json::json!({"extracted_from": "html"})
        )));
        assert!(!extraction_is_complete(None));
    }

    /// expect: "A scanned PDF (no text layer) surfaces the corpus OCR route,
    /// not an empty success" — the empty-success defect class this server
    /// forbids.
    #[tokio::test]
    async fn raw_fetch_pdf_without_text_layer_names_the_ocr_route() {
        let pdf = minimal_pdf("BT /F1 12 Tf 72 720 Td ET\n");
        let (url, _) = http_fixture(pdf_response(&pdf)).await;
        let provider = RawFetchProvider::new().expect("provider");
        let error = provider
            .extract(&url, &extract_options())
            .await
            .expect_err("no text layer must not be a bare success");
        let message = error.to_string();
        assert!(
            message.contains("corpus_ocr"),
            "names the OCR route: {message}"
        );
        assert!(message.contains("no text layer"), "{message}");
    }

    /// expect: "An unparseable PDF surfaces a typed extraction error, not a
    /// hang, a shell, or raw bytes."
    #[tokio::test]
    async fn raw_fetch_pdf_parse_failure_surfaces_typed_error() {
        let (url, _) = http_fixture(content_response("%PDF-1.6\nbinary data")).await;
        let provider = RawFetchProvider::new().expect("provider");
        let error = provider
            .extract(&url, &extract_options())
            .await
            .expect_err("garbage PDF must error");
        assert!(error.to_string().contains("PDF text extraction failed"));
    }

    /// Characterization pin (RA-SN-1 / Wave 2a): exact `WebError` variant
    /// classification and multi-line text-layer extraction before replacing
    /// `pdf-extract` with bounded `pdftotext - -`.
    #[tokio::test]
    async fn raw_fetch_pdf_characterization_variants_and_multiline_text() {
        let provider = RawFetchProvider::new().expect("provider");

        // Multi-line text-layer PDF returns format="markdown" with all lines.
        let multiline = minimal_pdf(
            "BT /F1 12 Tf 72 720 Td (First Paragraph Line) Tj 0 -18 Td (Second Paragraph Line) Tj ET\n",
        );
        let (url, _) = http_fixture(pdf_response(&multiline)).await;
        let extracted = provider
            .extract(&url, &extract_options())
            .await
            .expect("multi-line PDF extracts");
        assert_eq!(extracted.format, "markdown");
        assert!(
            extracted.content.contains("First Paragraph Line"),
            "content: {}",
            extracted.content
        );
        assert!(
            extracted.content.contains("Second Paragraph Line"),
            "content: {}",
            extracted.content
        );

        // Scanned / empty text layer maps specifically to ProviderUnavailable.
        let empty = minimal_pdf("BT /F1 12 Tf 72 720 Td ET\n");
        let (url, _) = http_fixture(pdf_response(&empty)).await;
        let err = provider
            .extract(&url, &extract_options())
            .await
            .expect_err("empty text layer must fail");
        assert!(
            matches!(err, WebError::ProviderUnavailable(_)),
            "expected ProviderUnavailable, got {err:?}"
        );

        // Malformed PDF bytes map specifically to ProviderError.
        let (url, _) = http_fixture(pdf_response(b"%PDF-1.7\nnot a valid xref\n")).await;
        let err = provider
            .extract(&url, &extract_options())
            .await
            .expect_err("corrupt PDF must fail");
        assert!(
            matches!(err, WebError::ProviderError(_)),
            "expected ProviderError, got {err:?}"
        );
    }

    #[tokio::test]
    async fn run_pdftotext_bytes_handles_missing_binary_timeout_and_stdout_cap() {
        // Missing binary surfaces ProviderUnavailable (never empty success).
        let err = run_pdftotext_bytes(
            "nonexistent-pdftotext-binary-kask-test",
            b"%PDF-1.4\n",
            Duration::from_secs(5),
            1024,
        )
        .await
        .expect_err("missing binary must fail");
        assert!(
            matches!(err, WebError::ProviderUnavailable(_)),
            "expected ProviderUnavailable, got {err:?}"
        );

        // Stalled child times out promptly and is reaped via kill_on_drop.
        let started = std::time::Instant::now();
        let err = run_pdf_command_bytes("sleep", &["30"], b"", Duration::from_millis(100), 1024)
            .await
            .expect_err("stalled child must time out");
        assert!(
            matches!(err, WebError::ProviderUnavailable(ref msg) if msg.contains("timed out")),
            "expected ProviderUnavailable timeout, got {err:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "timeout did not fire promptly: {:?}",
            started.elapsed()
        );

        // Stdout byte cap truncates cleanly and reports truncated=true.
        let pdf = minimal_pdf("BT /F1 12 Tf 72 720 Td (ABCDEFGHIJKLMNOPQRSTUVWXYZ) Tj ET\n");
        let (text, truncated) = run_pdftotext_bytes("pdftotext", &pdf, Duration::from_secs(10), 8)
            .await
            .expect("capped extraction succeeds");
        assert!(
            truncated,
            "output exceeding 8 bytes must be flagged truncated"
        );
        assert!(text.len() <= 8, "text len {} exceeded cap 8", text.len());

        // Large output exceeding PIPE_BUF (>128 KiB) must truncate cleanly
        // without SIGPIPE failure, and must not split a multi-byte UTF-8 char.
        let large_utf8 = "é—中".repeat(25_000); // ~200 KiB of multi-byte UTF-8
        let (capped, was_truncated) = run_pdf_command_bytes(
            "cat",
            &[],
            large_utf8.as_bytes(),
            Duration::from_secs(10),
            10,
        )
        .await
        .expect("large capped output must not fail with SIGPIPE");
        assert!(was_truncated);
        assert!(
            capped.len() <= 10,
            "capped len {} exceeded 10",
            capped.len()
        );
        assert!(
            !capped.contains('\u{FFFD}'),
            "truncation must not split UTF-8 codepoints: {capped:?}"
        );
    }

    /// expect: "A redirect must not carry my fetch into loopback services." [P4]
    /// pre: the origin serves a redirect to a loopback literal; the initial URL
    /// is assumed validated upstream (the pool boundary's job).
    /// post: the hop is rejected before any request reaches the sentinel, and
    /// the surfaced error names the loopback rejection.
    #[tokio::test]
    async fn redirect_to_loopback_literal_is_rejected_before_request() {
        let (sentinel_url, sentinel_hits) = http_fixture(content_response("sentinel-body")).await;
        let (origin_url, origin_hits) =
            http_fixture(redirect_response(&format!("{sentinel_url}/sentinel"))).await;

        let provider = RawFetchProvider::new().expect("provider");
        let error = provider
            .extract(&format!("{origin_url}/page"), &extract_options())
            .await
            .expect_err("redirect to a loopback literal must be rejected");

        assert!(
            error.to_string().contains("Loopback"),
            "error must name the loopback rejection: {error}"
        );
        assert_eq!(
            sentinel_hits.load(Ordering::SeqCst),
            0,
            "the forbidden sentinel must not receive a request"
        );
        assert_eq!(
            origin_hits.load(Ordering::SeqCst),
            1,
            "exactly the initial request is made"
        );
    }

    /// expect: "A redirect must not reach the cloud metadata endpoint." [P4]
    /// pre: the origin redirects to the 169.254.169.254 metadata address.
    /// post: the hop is rejected with the private-IP reason before connecting.
    #[tokio::test]
    async fn redirect_to_private_literal_is_rejected() {
        let (origin_url, _origin_hits) = http_fixture(redirect_response(
            "http://169.254.169.254/latest/meta-data/",
        ))
        .await;

        let provider = RawFetchProvider::new().expect("provider");
        let error = provider
            .extract(&format!("{origin_url}/page"), &extract_options())
            .await
            .expect_err("redirect to the metadata endpoint must be rejected");

        assert!(
            error.to_string().contains("Private IP"),
            "error must name the private-IP rejection: {error}"
        );
    }

    /// expect: "A hostname redirect cannot resolve my fetch into loopback." [P4]
    /// pre: the origin redirects to `localhost` (a DNS name, so the sync policy
    /// cannot judge it); the validating resolver runs at connect time.
    /// post: the resolution is rejected before any connection, and the error
    /// names the host and its loopback address.
    #[tokio::test]
    async fn redirect_to_localhost_name_is_rejected_by_connect_time_resolver() {
        let (sentinel_url, sentinel_hits) = http_fixture(content_response("sentinel-body")).await;
        let sentinel_port = sentinel_url.rsplit(':').next().expect("port");
        let (origin_url, origin_hits) = http_fixture(redirect_response(&format!(
            "http://localhost:{sentinel_port}/sentinel"
        )))
        .await;

        let provider = RawFetchProvider::new().expect("provider");
        let error = provider
            .extract(&format!("{origin_url}/page"), &extract_options())
            .await
            .expect_err("a redirect resolving to loopback must be rejected");

        assert!(
            error.to_string().contains("resolves to loopback"),
            "error must name the hostname resolution: {error}"
        );
        assert_eq!(
            sentinel_hits.load(Ordering::SeqCst),
            0,
            "the resolver must reject before connecting"
        );
        assert_eq!(
            origin_hits.load(Ordering::SeqCst),
            1,
            "exactly the initial request is made"
        );
    }

    /// expect: "Redirect chains are bounded, and public destinations stay
    /// reachable." [P4]
    #[test]
    fn redirect_decision_bounds_cycles_and_forbidden_targets() {
        let public = reqwest::Url::parse("https://example.com/page").expect("public target");
        let second = reqwest::Url::parse("https://example.org/page").expect("public target");

        // Permitted hop within the bound is followed.
        assert!(check_redirect_target(&public, &[]).is_ok());
        assert!(check_redirect_target(&second, std::slice::from_ref(&public)).is_ok());

        // Hop bound: a chain already MAX_REDIRECTS long is refused.
        let full_chain: Vec<reqwest::Url> = (0..MAX_REDIRECTS)
            .map(|index| {
                reqwest::Url::parse(&format!("https://hop-{index}.example.com/page"))
                    .expect("chain target")
            })
            .collect();
        let bound = check_redirect_target(&public, &full_chain).unwrap_err();
        assert!(bound.to_string().contains("too many redirects"), "{bound}");

        // Cycle: returning to a visited URL is refused.
        let cycle = check_redirect_target(&public, &[second, public.clone()]).unwrap_err();
        assert!(cycle.to_string().contains("redirect loop"), "{cycle}");

        // Forbidden literals (including RFC 5737 TEST-NET-3 documentation space) are refused regardless of chain depth.
        for forbidden in [
            "http://127.0.0.1:9/x",
            "http://169.254.169.254/latest/",
            "http://0.0.0.0/",
            "http://203.0.113.7/page",
            "http://[::1]/",
            "http://[64:ff9b::7f00:1]/",
        ] {
            let target = reqwest::Url::parse(forbidden).expect("forbidden target");
            let error = check_redirect_target(&target, std::slice::from_ref(&public)).unwrap_err();
            assert!(
                error.to_string().contains("rejected"),
                "forbidden redirect target {forbidden} must be refused: {error}"
            );
        }

        // Scheme and credential redirects are refused too.
        assert!(
            check_redirect_target(
                &reqwest::Url::parse("ftp://example.com/x").expect("scheme target"),
                &[]
            )
            .is_err()
        );
        assert!(
            check_redirect_target(
                &reqwest::Url::parse("https://user:pass@example.com/x").expect("cred target"),
                &[]
            )
            .is_err()
        );
    }

    /// expect: "The resolver itself refuses loopback resolutions." [P4]
    #[tokio::test]
    async fn validating_resolver_rejects_loopback_resolution() {
        let name = "localhost".parse::<reqwest::dns::Name>().expect("name");
        let resolver = hkask_mcp_server::http_guard::ValidatingDnsResolver::strict();
        let error = match reqwest::dns::Resolve::resolve(&resolver, name).await {
            Err(error) => error,
            Ok(_) => panic!("localhost resolves to loopback and must be refused"),
        };
        assert!(
            error.to_string().contains("resolves to loopback"),
            "error must name the offending resolution: {error}"
        );
    }
}
