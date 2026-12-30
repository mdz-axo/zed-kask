//! SSRF-safe, bounded public-HTTPS fetcher with conditional ETag/Last-Modified support.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use hkask_types::hashing::sha256_bytes;
use reqwest::header::{
    ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED, LOCATION, USER_AGENT,
};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::net::lookup_host;
use url::Url;

use crate::error::ListenError;

/// Conditional-fetch cache metadata stored under `{data_dir}/mcp/listening/state.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCacheEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_sha256: Option<String>,
}

pub const MAX_REDIRECTS: usize = 5;
pub const MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
pub const REQUEST_TIMEOUT_SECS: u64 = 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchOutcome {
    NotModified {
        final_url: String,
    },
    Body {
        bytes: Vec<u8>,
        final_url: String,
        etag: Option<String>,
        last_modified: Option<String>,
        sha256: String,
    },
}

/// Validate that a URL uses public `https://`, carries no embedded credentials,
/// and does not target a localhost/private/link-local literal IP.
pub fn validate_public_https_url(raw: &str) -> Result<Url, ListenError> {
    let url = Url::parse(raw).map_err(|e| ListenError::UnsafeUrl {
        url: raw.to_string(),
        reason: format!("invalid URL: {e}"),
    })?;
    if url.scheme() != "https" {
        return Err(ListenError::UnsafeUrl {
            url: raw.to_string(),
            reason: "only https:// URLs are permitted".into(),
        });
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ListenError::UnsafeUrl {
            url: raw.to_string(),
            reason: "URL must not carry embedded credentials".into(),
        });
    }
    let host = url.host_str().ok_or_else(|| ListenError::UnsafeUrl {
        url: raw.to_string(),
        reason: "URL has no host".into(),
    })?;
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
        return Err(ListenError::UnsafeUrl {
            url: raw.to_string(),
            reason: "local hostnames are refused".into(),
        });
    }
    if let Ok(ip) = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        && !is_public_ip(ip)
    {
        return Err(ListenError::UnsafeUrl {
            url: raw.to_string(),
            reason: format!("non-public IP address `{ip}` is refused"),
        });
    }
    Ok(url)
}

/// True only for globally routable unicast IPv4/IPv6 addresses.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    let is_cgnat = a == 100 && (64..=127).contains(&b);
    let is_benchmark = a == 198 && (b == 18 || b == 19);
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_broadcast()
        && !ip.is_documentation()
        && !ip.is_multicast()
        && !ip.is_unspecified()
        && a != 0
        && !is_cgnat
        && !is_benchmark
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    let is_ula = (seg0 & 0xfe00) == 0xfc00;
    let is_link_local = (seg0 & 0xffc0) == 0xfe80;
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast() && !is_ula && !is_link_local
}

async fn verify_resolved_ips_public(url: &Url) -> Result<(), ListenError> {
    let host = url.host_str().ok_or_else(|| ListenError::UnsafeUrl {
        url: url.to_string(),
        reason: "URL has no host".into(),
    })?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = lookup_host((host, port))
        .await
        .map_err(|e| ListenError::Http {
            url: url.to_string(),
            message: format!("DNS resolution failed: {e}"),
        })?;
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if !is_public_ip(addr.ip()) {
            return Err(ListenError::UnsafeUrl {
                url: url.to_string(),
                reason: format!("resolved non-public IP `{}`", addr.ip()),
            });
        }
    }
    if !saw_any {
        return Err(ListenError::Http {
            url: url.to_string(),
            message: "DNS returned no addresses".into(),
        });
    }
    Ok(())
}

/// Fetch a public HTTPS URL with per-hop SSRF verification, bounded redirects,
/// bounded body size, and optional ETag/Last-Modified conditional headers.
pub async fn fetch_public_https(
    raw_url: &str,
    cache: Option<&FeedCacheEntry>,
    bearer_token: Option<&str>,
) -> Result<FetchOutcome, ListenError> {
    let client = Client::builder()
        .redirect_policy(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .build()
        .map_err(|e| ListenError::Http {
            url: raw_url.to_string(),
            message: e.to_string(),
        })?;

    let mut current = validate_public_https_url(raw_url)?;
    for hop in 0..=MAX_REDIRECTS {
        verify_resolved_ips_public(&current).await?;
        let mut req = client
            .get(current.clone())
            .header(USER_AGENT, "zed-kask-hkask-listen/0.42");
        if hop == 0
            && let Some(c) = cache
        {
            if let Some(etag) = &c.etag {
                req = req.header(IF_NONE_MATCH, etag);
            }
            if let Some(lm) = &c.last_modified {
                req = req.header(IF_MODIFIED_SINCE, lm);
            }
        }
        if let Some(tok) = bearer_token {
            req = req.bearer_auth(tok);
        }

        let resp = req.send().await.map_err(|e| ListenError::Http {
            url: current.to_string(),
            message: e.to_string(),
        })?;

        let status = resp.status();
        if status == StatusCode::NOT_MODIFIED {
            return Ok(FetchOutcome::NotModified {
                final_url: current.to_string(),
            });
        }
        if status.is_redirection() {
            if hop == MAX_REDIRECTS {
                return Err(ListenError::Http {
                    url: current.to_string(),
                    message: format!("exceeded {MAX_REDIRECTS} redirects"),
                });
            }
            let loc = resp
                .headers()
                .get(LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| ListenError::Http {
                    url: current.to_string(),
                    message: "redirect missing Location header".into(),
                })?;
            let next = current.join(loc).map_err(|e| ListenError::UnsafeUrl {
                url: loc.to_string(),
                reason: format!("invalid redirect URL: {e}"),
            })?;
            current = validate_public_https_url(next.as_str())?;
            continue;
        }
        if !status.is_success() {
            return Err(ListenError::Http {
                url: current.to_string(),
                message: format!("HTTP {status}"),
            });
        }

        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let last_modified = resp
            .headers()
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        let mut bytes = Vec::new();
        let mut resp = resp;
        while let Some(chunk) = resp.chunk().await.map_err(|e| ListenError::Http {
            url: current.to_string(),
            message: e.to_string(),
        })? {
            if bytes.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
                return Err(ListenError::BodyTooLarge {
                    url: current.to_string(),
                    max_bytes: MAX_BODY_BYTES,
                });
            }
            bytes.extend_from_slice(&chunk);
        }
        let sha256 = sha256_bytes(&bytes);
        return Ok(FetchOutcome::Body {
            bytes,
            final_url: current.to_string(),
            etag,
            last_modified,
            sha256,
        });
    }

    Err(ListenError::Http {
        url: raw_url.to_string(),
        message: "redirect loop terminated unexpectedly".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_refuses_http_localhost_private_ips_and_credentials() {
        assert!(validate_public_https_url("http://example.com/feed").is_err());
        assert!(validate_public_https_url("https://localhost/feed").is_err());
        assert!(validate_public_https_url("https://127.0.0.1/feed").is_err());
        assert!(validate_public_https_url("https://169.254.169.254/latest").is_err());
        assert!(validate_public_https_url("https://10.0.0.5/feed").is_err());
        assert!(validate_public_https_url("https://[::1]/feed").is_err());
        assert!(validate_public_https_url("https://user:pass@example.com/feed").is_err());
        assert!(validate_public_https_url("https://forecastingresearch.substack.com/feed").is_ok());
    }
}
