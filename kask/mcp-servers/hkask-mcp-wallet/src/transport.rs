//! SSRF-validating CDK transport (Threat T5).
//!
//! `HttpConnectorFactory::verify_dns` resolves and screens a mint host
//! before the wallet is built, but the CDK default transport re-resolves
//! at connect time — a DNS-rebinding window between the check and the
//! socket. This transport closes it: every connection is made by a
//! reqwest client whose resolver validates the addresses it returns
//! (`hkask_mcp_server::http_guard::ValidatingDnsResolver`), so the
//! address that was validated is the address that is dialed.
//!
//! Redirects and proxies are disabled: a redirect or proxy would move
//! the connection to a destination this transport never validated.

use async_trait::async_trait;
use cdk::wallet::HttpTransport;
use cdk_common::nuts::nut22::AuthToken;
use cdk_http_client::{HttpError, RawResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;
use url::Url;

/// A CDK transport whose DNS resolution is validated at connect time.
#[derive(Debug, Clone)]
pub(crate) struct ValidatingTransport {
    client: reqwest::Client,
    max_response_bytes: usize,
}

impl ValidatingTransport {
    pub(crate) fn new(allow_loopback: bool) -> Result<Self, HttpError> {
        let client = hkask_mcp_server::http_guard::build_ssrf_safe_client(
            crate::engine::mint_request_timeout(),
            allow_loopback,
        )
        .map_err(|error| HttpError::Build(error.to_string()))?;
        let max_response_bytes =
            usize::try_from(hkask_mcp_server::server::resolve_max_read_bytes())
                .unwrap_or(usize::MAX);
        Ok(Self {
            client,
            max_response_bytes,
        })
    }
}

/// Read a mint response body through the shared bounded reader. A mint is
/// allowlisted, not trusted: a compromised or malfunctioning mint must not
/// be able to OOM the wallet with an unbounded body.
async fn read_body_capped(
    response: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, HttpError> {
    hkask_mcp_server::http_guard::read_response_bytes_bounded(response, max_bytes)
        .await
        .map_err(|error| HttpError::Other(format!("mint response body read failed: {error}")))
}

fn map_reqwest(error: reqwest::Error) -> HttpError {
    if error.is_timeout() {
        HttpError::Timeout
    } else if error.is_connect() {
        HttpError::Connection(error.to_string())
    } else {
        HttpError::Other(error.to_string())
    }
}

#[async_trait]
impl HttpTransport for ValidatingTransport {
    fn with_proxy(
        &mut self,
        _proxy: Url,
        _host_matcher: Option<&str>,
        _accept_invalid_certs: bool,
    ) -> Result<(), HttpError> {
        // A proxy resolves the destination on our behalf, so the
        // connect-time resolver could only validate the proxy. Refuse
        // rather than silently bypass the SSRF perimeter.
        Err(HttpError::Other(
            "the SSRF-validating mint transport does not support proxies".to_string(),
        ))
    }

    async fn http_get<R>(&self, url: Url, auth: Option<AuthToken>) -> Result<R, HttpError>
    where
        R: DeserializeOwned,
    {
        self.http_get_raw(url, auth).await?.json_or_status_error()
    }

    async fn http_get_raw(
        &self,
        url: Url,
        auth: Option<AuthToken>,
    ) -> Result<RawResponse, HttpError> {
        let mut request = self.client.get(url.as_str());
        if let Some(auth) = auth {
            request = request.header(auth.header_key(), auth.to_string());
        }
        let response = request.send().await.map_err(map_reqwest)?;
        let status = response.status().as_u16();
        let body = read_body_capped(response, self.max_response_bytes).await?;
        Ok(RawResponse::new(status, body))
    }

    async fn http_post<P, R>(
        &self,
        url: Url,
        auth_token: Option<AuthToken>,
        payload: &P,
    ) -> Result<R, HttpError>
    where
        P: Serialize + Send + Sync,
        R: DeserializeOwned,
    {
        let mut request = self.client.post(url.as_str()).json(payload);
        if let Some(auth) = auth_token {
            request = request.header(auth.header_key(), auth.to_string());
        }
        let response = request.send().await.map_err(map_reqwest)?;
        let status = response.status().as_u16();
        let body = read_body_capped(response, self.max_response_bytes).await?;
        RawResponse::new(status, body).json_or_status_error()
    }

    async fn http_post_form_raw<P>(
        &self,
        url: Url,
        auth_token: Option<AuthToken>,
        payload: &P,
    ) -> Result<RawResponse, HttpError>
    where
        P: Serialize + Send + Sync,
    {
        let mut request = self.client.post(url.as_str()).form(payload);
        if let Some(auth) = auth_token {
            request = request.header(auth.header_key(), auth.to_string());
        }
        let response = request.send().await.map_err(map_reqwest)?;
        let status = response.status().as_u16();
        let body = read_body_capped(response, self.max_response_bytes).await?;
        Ok(RawResponse::new(status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cdk::wallet::HttpTransport;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Serve one HTTP/1.1 JSON response on an ephemeral loopback port.
    async fn serve_once(body: &'static str) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = tokio::spawn(async move {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 4096];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        });
        (port, handle)
    }

    #[tokio::test]
    async fn loopback_is_refused_when_not_allowed() {
        let (port, server) = serve_once(r#"{"ok":true}"#).await;
        let transport = ValidatingTransport::new(false).expect("transport");
        let url = Url::parse(&format!("http://localhost:{port}/")).expect("url");
        let result = transport.http_get_raw(url, None).await;
        assert!(
            result.is_err(),
            "a loopback destination must be refused at connect time: {result:?}"
        );
        server.abort();
    }

    #[tokio::test]
    async fn loopback_is_allowed_when_enabled() {
        let (port, server) = serve_once(r#"{"ok":true}"#).await;
        let transport = ValidatingTransport::new(true).expect("transport");
        let url = Url::parse(&format!("http://localhost:{port}/")).expect("url");
        let value: serde_json::Value = transport
            .http_get(url, None)
            .await
            .expect("loopback is allowed by this transport");
        assert_eq!(value["ok"], true);
        server.await.expect("server task");
    }

    #[tokio::test]
    async fn oversized_response_body_is_refused() {
        let (port, server) = serve_once(r#"{"ok":true}"#).await;
        let mut transport = ValidatingTransport::new(true).expect("transport");
        transport.max_response_bytes = 4;
        let url = Url::parse(&format!("http://localhost:{port}/")).expect("url");
        let result = transport.http_get_raw(url, None).await;
        assert!(
            result.is_err(),
            "a body over the cap must be refused before it is buffered: {result:?}"
        );
        server.await.expect("server task");
    }

    #[test]
    fn proxy_is_refused() {
        let mut transport = ValidatingTransport::new(true).expect("transport");
        let error = transport
            .with_proxy(
                Url::parse("http://127.0.0.1:8080").expect("proxy url"),
                None,
                false,
            )
            .expect_err("a proxy would bypass connect-time validation");
        assert!(matches!(error, HttpError::Other(_)));
    }
}
