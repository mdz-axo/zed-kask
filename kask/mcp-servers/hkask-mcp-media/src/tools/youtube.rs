//! YouTube discovery and metadata via SerpApi.
//!
//! Search metadata belongs here, not in `YtDlpRunner`: SerpApi provides stable,
//! structured discovery fields without depending on a local extractor binary.
//! `yt-dlp` remains intentionally limited to `video_fetch`, where it retrieves
//! the selected video's media bytes for durable local publication.

use crate::types::YoutubeSearchRequest;
use crate::*;
use serde::Deserialize;

const SERPAPI_SEARCH_URL: &str = "https://serpapi.com/search";
const DEFAULT_MAX_RESULTS: usize = 20;
const MAX_RESULTS: usize = 50;
/// Timeout for the single SerpApi search request. Named separately from the
/// asset-download timeout so a retune of one cannot silently move the other.
const SERPAPI_SEARCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const SERPAPI_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const MAX_SERPAPI_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SERPAPI_ERROR_BODY_CHARS: usize = 256;

static SERPAPI_HTTP_CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

/// The HTTP client for SerpApi requests, bounded by both connect and total
/// timeouts — production caches via [`production_serpapi_client`]; a stalled
/// connection must refuse at the client bound (MD-C2).
fn serpapi_client(timeout: std::time::Duration) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .connect_timeout(timeout.min(SERPAPI_CONNECT_TIMEOUT))
        .timeout(timeout)
        .build()
}

fn production_serpapi_client() -> Result<&'static reqwest::Client, McpToolError> {
    if let Some(client) = SERPAPI_HTTP_CLIENT.get() {
        return Ok(client);
    }
    let client = serpapi_client(SERPAPI_SEARCH_TIMEOUT)
        .map_err(|error| McpToolError::internal(format!("build SerpApi HTTP client: {error}")))?;
    Ok(SERPAPI_HTTP_CLIENT.get_or_init(|| client))
}

async fn read_serpapi_response_body(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<String, McpToolError> {
    let bytes = hkask_mcp_server::http_guard::read_response_bytes_bounded(response, max_bytes)
        .await
        .map_err(|error| {
            McpToolError::unavailable(format!("SerpApi YouTube search body read failed: {error}"))
        })?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn sanitize_serpapi_error_body(body: &str) -> String {
    let mut out = String::with_capacity(MAX_SERPAPI_ERROR_BODY_CHARS + 3);
    let mut count = 0usize;
    let mut truncated = false;
    for (idx, word) in body.split_whitespace().enumerate() {
        if idx > 0 {
            if count >= MAX_SERPAPI_ERROR_BODY_CHARS {
                truncated = true;
                break;
            }
            out.push(' ');
            count += 1;
        }
        for ch in word.chars() {
            if count >= MAX_SERPAPI_ERROR_BODY_CHARS {
                truncated = true;
                break;
            }
            out.push(ch);
            count += 1;
        }
        if truncated {
            break;
        }
    }
    if truncated {
        out.push_str("...");
    }
    out
}

#[derive(Debug, Deserialize)]
struct SerpApiSearchResponse {
    #[serde(default)]
    video_results: Vec<SerpApiVideoResult>,
    error: Option<String>,
    serpapi_pagination: Option<SerpApiPagination>,
}

#[derive(Debug, Deserialize)]
struct SerpApiPagination {
    next: Option<String>,
    next_page_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SerpApiVideoResult {
    position_on_page: Option<u32>,
    title: String,
    link: String,
    video_id: Option<String>,
    channel: Option<SerpApiChannel>,
    published_date: Option<String>,
    views: Option<u64>,
    length: Option<String>,
    description: Option<String>,
    #[serde(default)]
    extensions: Vec<String>,
    thumbnail: Option<SerpApiThumbnail>,
}

#[derive(Debug, Deserialize)]
struct SerpApiChannel {
    name: String,
    verified: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SerpApiThumbnail {
    Url(String),
    Variants {
        #[serde(rename = "static")]
        static_url: Option<String>,
        rich: Option<String>,
    },
}

impl SerpApiThumbnail {
    fn url(self) -> Option<String> {
        match self {
            Self::Url(url) => Some(url),
            Self::Variants { static_url, rich } => static_url.or(rich),
        }
    }
}

fn duration_seconds(duration: &str) -> Option<u64> {
    let mut total = 0_u64;
    for part in duration.split(':') {
        total = total.checked_mul(60)?;
        total = total.checked_add(part.parse::<u64>().ok()?)?;
    }
    Some(total)
}

fn serpapi_error(message: String) -> McpToolError {
    let normalized = message.to_ascii_lowercase();
    if normalized.contains("api key") || normalized.contains("unauthorized") {
        McpToolError::permission_denied(format!(
            "SerpApi YouTube search authorization failed; check HKASK_SERPAPI_API_KEY: {message}"
        ))
    } else if normalized.contains("rate limit") || normalized.contains("quota") {
        McpToolError::rate_limited(format!("SerpApi YouTube search quota exhausted: {message}"))
    } else {
        McpToolError::unavailable(format!("SerpApi YouTube search failed: {message}"))
    }
}

fn parse_search_response(
    body: &str,
    max_results: usize,
) -> Result<serde_json::Value, McpToolError> {
    let response: SerpApiSearchResponse = serde_json::from_str(body).map_err(|error| {
        McpToolError::unavailable(format!(
            "SerpApi YouTube search returned malformed JSON: {error}"
        ))
    })?;
    if let Some(error) = response.error {
        return Err(serpapi_error(error));
    }

    let provider_result_count = response.video_results.len();
    let continuation_available = response.serpapi_pagination.is_some_and(|pagination| {
        pagination
            .next
            .as_deref()
            .is_some_and(|next| !next.trim().is_empty())
            || pagination
                .next_page_token
                .as_deref()
                .is_some_and(|token| !token.trim().is_empty())
    });
    let videos = response
        .video_results
        .into_iter()
        .take(max_results)
        .map(|video| {
            let duration_seconds = video.length.as_deref().and_then(duration_seconds);
            let (channel, channel_verified) = video
                .channel
                .map(|channel| (Some(channel.name), channel.verified.unwrap_or(false)))
                .unwrap_or((None, false));
            serde_json::json!({
                "position": video.position_on_page,
                "title": video.title,
                "url": video.link,
                "video_id": video.video_id,
                "channel": channel,
                "channel_verified": channel_verified,
                "published_date": video.published_date,
                "views": video.views,
                "duration": video.length,
                "duration_seconds": duration_seconds,
                "description": video.description,
                "extensions": video.extensions,
                "thumbnail_url": video.thumbnail.and_then(SerpApiThumbnail::url),
            })
        })
        .collect::<Vec<_>>();

    Ok(serde_json::json!({
        "provider": "serpapi",
        "result_scope": "single_provider_page",
        "requested_max_results": max_results,
        "count": videos.len(),
        "more_results_available": continuation_available || provider_result_count > videos.len(),
        "provider_pages_fetched": 1,
        "provider_request_limit": 1,
        "videos": videos,
    }))
}

#[tool_router(router = youtube_router, vis = "pub")]
impl MediaServer {
    /// Search YouTube and return structured metadata from SerpApi.
    ///
    /// This path deliberately does not invoke `yt-dlp`. Use `video_fetch` only
    /// after selecting a result when a durable local media Asset is required.
    #[tool(
        description = "Search one YouTube provider page through one paid SerpApi request and return structured video metadata including views, duration, channel, publication date, provider extensions, and URL. max_results caps that one page; the response discloses count, more_results_available, provider_pages_fetched, and provider_request_limit. Does not download media; use video_fetch for that. A stalled provider connection is refused after 60 s."
    )]
    pub async fn youtube_search(
        &self,
        Parameters(YoutubeSearchRequest { query, max_results }): Parameters<YoutubeSearchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "youtube_search", async {
            // A paid provider request is heavy work; share the four-slot
            // authority instead of bypassing it.
            let _admission = self.admit_heavy_operation()?;
            if query.trim().is_empty() {
                return Err(McpToolError::invalid_argument("query must not be empty"));
            }
            let max_results = max_results.unwrap_or(DEFAULT_MAX_RESULTS as u32) as usize;
            if !(1..=MAX_RESULTS).contains(&max_results) {
                return Err(McpToolError::invalid_argument(format!(
                    "max_results must be between 1 and {MAX_RESULTS}"
                )));
            }
            let api_key = self.serpapi_key.as_deref().ok_or_else(|| {
                McpToolError::permission_denied("youtube_search requires HKASK_SERPAPI_API_KEY")
            })?;

            let client = production_serpapi_client()?;
            let response = client
                .get(SERPAPI_SEARCH_URL)
                .query(&[
                    ("engine", "youtube"),
                    ("search_query", query.trim()),
                    ("api_key", api_key),
                ])
                .send()
                .await
                .map_err(|error| {
                    McpToolError::unavailable(format!(
                        "SerpApi YouTube search request failed: {}",
                        error.without_url()
                    ))
                })?;
            let status = response.status();
            let body = read_serpapi_response_body(response, MAX_SERPAPI_RESPONSE_BYTES).await?;
            if !status.is_success() {
                let message = format!("HTTP {status}: {}", sanitize_serpapi_error_body(&body));
                if matches!(status.as_u16(), 401 | 403) {
                    return Err(McpToolError::permission_denied(format!(
                        "SerpApi YouTube search authorization failed; check HKASK_SERPAPI_API_KEY: {message}"
                    )));
                }
                if status.as_u16() == 429 {
                    return Err(McpToolError::rate_limited(format!(
                        "SerpApi YouTube search rate limit reached: {message}"
                    )));
                }
                return Err(McpToolError::unavailable(format!(
                    "SerpApi YouTube search failed: {message}"
                )));
            }

            parse_search_response(&body, max_results)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ranking_metadata_without_downloader_fields() -> Result<(), Box<dyn std::error::Error>>
    {
        let body = r#"{
            "video_results": [{
                "position_on_page": 3,
                "title": "Kurt Vonnegut on the Shapes of Stories",
                "link": "https://www.youtube.com/watch?v=example",
                "video_id": "example",
                "channel": {"name": "Archive", "verified": true},
                "published_date": "10 years ago",
                "views": 2199896,
                "length": "7:49",
                "description": "Vonnegut explains story graphs.",
                "extensions": ["HD", "CC"],
                "thumbnail": {"static": "https://example.test/thumb.jpg"}
            }]
        }"#;

        let parsed = parse_search_response(body, 20)?;
        assert_eq!(parsed["provider"], "serpapi");
        assert_eq!(parsed["result_scope"], "single_provider_page");
        assert_eq!(parsed["requested_max_results"], 20);
        assert_eq!(parsed["provider_pages_fetched"], 1);
        assert_eq!(parsed["provider_request_limit"], 1);
        assert_eq!(parsed["more_results_available"], false);
        assert_eq!(parsed["videos"][0]["views"], 2_199_896);
        assert_eq!(parsed["videos"][0]["duration_seconds"], 469);
        assert_eq!(parsed["videos"][0]["channel_verified"], true);
        assert_eq!(parsed["videos"][0]["extensions"][0], "HD");
        Ok(())
    }

    #[test]
    fn surfaces_provider_error_instead_of_empty_results() {
        let error = parse_search_response(r#"{"error":"Invalid API key"}"#, 20)
            .expect_err("provider error must surface");
        assert!(error.to_string().contains("permission_denied"));
        assert!(error.to_string().contains("HKASK_SERPAPI_API_KEY"));
    }

    /// expect: One paid provider page reconciles requested, returned, and remaining cardinality.
    /// [P7] Motivating: users can predict both result scope and search cost.
    #[test]
    fn one_page_contract_discloses_truncation_continuation_and_cost()
    -> Result<(), Box<dyn std::error::Error>> {
        let body = r#"{
            "video_results": [
                {"title":"first","link":"https://youtube.com/watch?v=1"},
                {"title":"second","link":"https://youtube.com/watch?v=2"}
            ],
            "serpapi_pagination": {
                "next": "https://serpapi.com/search?next_page_token=secret",
                "next_page_token": "secret"
            }
        }"#;
        let parsed = parse_search_response(body, 1)?;
        assert_eq!(parsed["requested_max_results"], 1);
        assert_eq!(parsed["count"], 1);
        assert_eq!(parsed["more_results_available"], true);
        assert_eq!(parsed["provider_pages_fetched"], 1);
        assert_eq!(parsed["provider_request_limit"], 1);
        assert!(
            parsed.get("next").is_none(),
            "continuation secret must not leak"
        );
        Ok(())
    }

    #[test]
    fn malformed_continuation_is_not_treated_as_exhausted_results() {
        let error = parse_search_response(
            r#"{"video_results":[],"serpapi_pagination":{"next":42}}"#,
            20,
        )
        .expect_err("malformed continuation must surface");
        assert!(error.to_string().contains("malformed JSON"));
    }

    #[test]
    fn provider_quota_error_is_rate_limited() {
        let error = parse_search_response(r#"{"error":"Rate limit quota exceeded"}"#, 20)
            .expect_err("quota exhaustion must surface");
        assert!(error.to_string().contains("rate_limited"));
    }

    #[test]
    fn parses_hour_and_minute_durations() {
        assert_eq!(duration_seconds("7:49"), Some(469));
        assert_eq!(duration_seconds("1:02:03"), Some(3723));
        assert_eq!(duration_seconds("live"), None);
    }

    /// MD-C2: the request is bounded by the SerpApi timeout — a
    /// stalled connection must refuse at the client bound, not hold the
    /// call open until the caller gives up.
    #[tokio::test]
    async fn serpapi_request_times_out_against_a_stalled_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local address");
        // Accept and stall: the request connects, then waits forever.
        let hold = std::thread::spawn(move || {
            let _accepted = listener.accept();
            std::thread::sleep(std::time::Duration::from_secs(30));
        });
        let client = serpapi_client(std::time::Duration::from_millis(300)).expect("client");
        let sent = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            client.get(format!("http://{addr}/")).send(),
        )
        .await
        .expect("the request must resolve inside the outer guard");
        assert!(
            sent.is_err(),
            "a stalled connection must refuse at the client timeout"
        );
        drop(hold);
    }

    async fn assert_oversized_serpapi_response_rejected(with_content_length: bool) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req = [0u8; 512];
            let _ = socket.read(&mut req).await;
            let body = "x".repeat(4_096);
            let resp = if with_content_length {
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            } else {
                format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}")
            };
            let _ = socket.write_all(resp.as_bytes()).await;
        });
        let client = serpapi_client(std::time::Duration::from_secs(5)).expect("client");
        let response = client
            .get(format!("http://{addr}/"))
            .send()
            .await
            .expect("response");
        let error = read_serpapi_response_body(response, 1_024)
            .await
            .expect_err("oversized body must be rejected");
        assert!(
            error.to_string().contains("1024-byte limit"),
            "unexpected error: {error}"
        );
        server.await.expect("server task");
    }

    #[tokio::test]
    async fn serpapi_response_reader_rejects_oversized_content_length_and_streamed_body() {
        assert_oversized_serpapi_response_rejected(true).await;
        assert_oversized_serpapi_response_rejected(false).await;
    }

    #[test]
    fn serpapi_error_body_is_truncated_and_single_line() {
        let raw = format!("<html>\n  <body>{}</body>\n</html>", "a".repeat(500));
        let sanitized = sanitize_serpapi_error_body(&raw);
        assert!(!sanitized.contains('\n'));
        assert!(sanitized.ends_with("..."));
        assert!(sanitized.chars().count() <= MAX_SERPAPI_ERROR_BODY_CHARS + 3);
    }
}
