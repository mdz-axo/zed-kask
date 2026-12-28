//! Guarded Nostr WebSocket transport.
//!
//! The default `nostr-sdk` transport resolves and dials a relay hostname in
//! one step, so a hostname that passes a separate public-address check can
//! resolve to a loopback/private address at connect time. This module closes
//! that gap: it resolves once, rejects any non-public address, connects to one
//! of the validated socket addresses, and performs the TLS/WebSocket
//! handshake with the original URL so SNI and the HTTP Host header are
//! preserved.
//!
//! Only `wss://` public endpoints and loopback `ws://` endpoints are
//! supported. A plain `ws://` endpoint must be loopback; production Nostr
//! clients reject it before reaching this transport, and relay sync accepts
//! only `wss://`. Loopback `wss://` is available only when the caller
//! explicitly enables `allow_loopback` for a test fixture.

use std::fmt;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};

use async_wsocket::Message;
use futures::future::BoxFuture;
use futures::{Sink, StreamExt};
use nostr_sdk::error::Error;
use nostr_sdk::transport::websocket::{WebSocketSink, WebSocketStream, WebSocketTransport};
use tokio::net::TcpStream;
use tokio_rustls::rustls;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::{Connector, client_async_tls_with_config};

/// True when the URL's authority carries userinfo (`user@host`). Relay
/// admission rejects it: credentials in a relay URL are a leak and change
/// the connection's identity semantics.
#[must_use]
pub fn relay_url_has_credentials(url: &nostr_sdk::prelude::RelayUrl) -> bool {
    let text = url.as_str();
    let authority = text
        .split_once("://")
        .map_or(text, |(_scheme, rest)| rest)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    authority.contains('@')
}

/// True when an IPv4 address is a globally routable public address.
#[must_use]
pub fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    hkask_types::net_guard::is_public_ipv4(ip)
}

/// True when an IPv6 address is publicly routable and not a NAT64-synthesized
/// address (which can bridge to private IPv4 destinations).
#[must_use]
pub fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    hkask_types::net_guard::is_public_ipv6(ip) && !hkask_types::net_guard::is_nat64_ipv6(ip)
}

/// True when a domain name is a public FQDN (rejects single-label names that
/// resolve through local search domains).
#[must_use]
pub fn is_public_domain(name: &str) -> bool {
    hkask_types::net_guard::is_public_fqdn(name)
}

/// True when the relay URL's literal host is outside this machine and private
/// networks (including NAT64 IPv6 and single-label local domains).
#[must_use]
pub fn relay_host_is_public(url: &nostr_sdk::prelude::RelayUrl) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => is_public_domain(name),
        Some(url::Host::Ipv4(ip)) => is_public_ipv4(ip),
        Some(url::Host::Ipv6(ip)) => is_public_ipv6(ip),
        None => false,
    }
}

/// How a relay hostname is resolved before the guarded connection.
pub trait HostResolver: fmt::Debug + Send + Sync {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> BoxFuture<'a, io::Result<Vec<SocketAddr>>>;
}

/// The system resolver used by production callers.
#[derive(Debug)]
struct SystemResolver;

impl HostResolver for SystemResolver {
    fn resolve<'a>(
        &'a self,
        host: &'a str,
        port: u16,
    ) -> BoxFuture<'a, io::Result<Vec<SocketAddr>>> {
        Box::pin(async move {
            let addrs = tokio::net::lookup_host((host, port)).await?;
            Ok(addrs.collect())
        })
    }
}

/// Why a guarded relay connection was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum GuardedTransportError {
    #[error("relay URL has no host")]
    MissingHost,
    #[error("relay URL has no port")]
    MissingPort,
    #[error("relay URL scheme must be ws or wss")]
    UnsupportedScheme,
    #[error("proxy relay connections are not supported by the guarded transport")]
    ProxyUnsupported,
    #[error("DNS resolution failed for {host}: {source}")]
    Resolve { host: String, source: io::Error },
    #[error("DNS returned no addresses for {host}")]
    NoAddresses { host: String },
    #[error("refused: {host} resolved to non-public address {ip}")]
    NonPublicAddress { host: String, ip: IpAddr },
    #[error("could not connect to any validated address for {host}: {source}")]
    Connect { host: String, source: io::Error },
    #[error("TLS configuration failed: {0}")]
    TlsConfig(String),
    #[error("WebSocket transport failed: {0}")]
    WebSocket(String),
}

/// A `nostr-sdk` WebSocket transport that binds DNS validation to the actual
/// connection.
#[derive(Clone)]
pub struct GuardedWebsocketTransport {
    resolver: Arc<dyn HostResolver>,
    allow_loopback: bool,
    tls: Arc<OnceLock<Result<Arc<rustls::ClientConfig>, rustls::Error>>>,
}

impl fmt::Debug for GuardedWebsocketTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuardedWebsocketTransport")
            .field("allow_loopback", &self.allow_loopback)
            .finish_non_exhaustive()
    }
}

impl GuardedWebsocketTransport {
    /// Production transport: public `wss://` endpoints only, plus loopback
    /// `ws://` for the local relay.
    #[must_use]
    pub fn system(allow_loopback: bool) -> Self {
        Self::with_resolver(Arc::new(SystemResolver), allow_loopback)
    }

    #[must_use]
    pub fn with_resolver(resolver: Arc<dyn HostResolver>, allow_loopback: bool) -> Self {
        Self {
            resolver,
            allow_loopback,
            tls: Arc::new(OnceLock::new()),
        }
    }

    #[cfg(test)]
    fn with_tls_config(
        resolver: Arc<dyn HostResolver>,
        allow_loopback: bool,
        tls: Arc<rustls::ClientConfig>,
    ) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(Ok(tls));
        Self {
            resolver,
            allow_loopback,
            tls: Arc::new(cell),
        }
    }

    fn tls_config(&self) -> Result<Arc<rustls::ClientConfig>, GuardedTransportError> {
        self.tls
            .get_or_init(|| {
                let mut roots = rustls::RootCertStore::empty();
                roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
                let config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()?
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                Ok(Arc::new(config))
            })
            .as_ref()
            .map(Arc::clone)
            .map_err(|error| GuardedTransportError::TlsConfig(error.to_string()))
    }

    async fn resolve_and_validate(
        &self,
        scheme: &str,
        host: &str,
        port: u16,
    ) -> Result<Vec<SocketAddr>, GuardedTransportError> {
        let addrs = if let Ok(ip) = host.parse::<IpAddr>() {
            vec![SocketAddr::new(ip, port)]
        } else {
            self.resolver.resolve(host, port).await.map_err(|source| {
                GuardedTransportError::Resolve {
                    host: host.to_string(),
                    source,
                }
            })?
        };
        if addrs.is_empty() {
            return Err(GuardedTransportError::NoAddresses {
                host: host.to_string(),
            });
        }

        for addr in &addrs {
            let ip = addr.ip();
            let allowed = if scheme == "ws" {
                // Plaintext is only ever permitted to loopback. Production
                // callers reject ws:// before reaching this transport.
                ip.is_loopback()
            } else if self.allow_loopback && ip.is_loopback() {
                true
            } else {
                match ip {
                    IpAddr::V4(v4) => hkask_types::net_guard::is_public_ipv4(v4),
                    IpAddr::V6(v6) => {
                        hkask_types::net_guard::is_public_ipv6(v6)
                            && !hkask_types::net_guard::is_nat64_ipv6(v6)
                    }
                }
            };
            if !allowed {
                return Err(GuardedTransportError::NonPublicAddress {
                    host: host.to_string(),
                    ip,
                });
            }
        }
        Ok(addrs)
    }
}

async fn connect_any(addrs: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut last_error = None;
    for addr in addrs {
        match TcpStream::connect(addr).await {
            Ok(stream) => return Ok(stream),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no addresses")))
}

fn into_tungstenite(message: Message) -> tungstenite::Message {
    match message {
        Message::Text(text) => tungstenite::Message::Text(text.into()),
        Message::Binary(data) => tungstenite::Message::Binary(data.into()),
        Message::Ping(data) => tungstenite::Message::Ping(data.into()),
        Message::Pong(data) => tungstenite::Message::Pong(data.into()),
        Message::Close(frame) => tungstenite::Message::Close(frame.map(|frame| CloseFrame {
            code: CloseCode::from(frame.code),
            reason: frame.reason.into(),
        })),
    }
}

fn from_tungstenite(message: tungstenite::Message) -> Message {
    match message {
        tungstenite::Message::Text(text) => Message::Text(text.to_string()),
        tungstenite::Message::Binary(data) => Message::Binary(data.to_vec()),
        tungstenite::Message::Ping(data) => Message::Ping(data.to_vec()),
        tungstenite::Message::Pong(data) => Message::Pong(data.to_vec()),
        tungstenite::Message::Close(frame) => Message::Close(frame.map(Into::into)),
        tungstenite::Message::Frame(_) => Message::Binary(Vec::new()),
    }
}

struct GuardedSink<S>(Pin<Box<S>>);

impl<S> Sink<Message> for GuardedSink<S>
where
    S: Sink<tungstenite::Message>,
    S::Error: std::error::Error + Send + Sync + 'static,
{
    type Error = Error;

    fn poll_ready(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.as_mut().poll_ready(cx).map_err(Error::transport)
    }

    fn start_send(mut self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
        self.0
            .as_mut()
            .start_send(into_tungstenite(item))
            .map_err(Error::transport)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.as_mut().poll_flush(cx).map_err(Error::transport)
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.as_mut().poll_close(cx).map_err(Error::transport)
    }
}

impl WebSocketTransport for GuardedWebsocketTransport {
    fn support_ping(&self) -> bool {
        true
    }

    fn connect<'a>(
        &'a self,
        url: &'a url::Url,
        proxy: Option<SocketAddr>,
    ) -> BoxFuture<'a, Result<(WebSocketSink, WebSocketStream), Error>> {
        Box::pin(async move {
            if proxy.is_some() {
                return Err(Error::transport(GuardedTransportError::ProxyUnsupported));
            }
            let scheme = url.scheme();
            if scheme != "ws" && scheme != "wss" {
                return Err(Error::transport(GuardedTransportError::UnsupportedScheme));
            }
            let host = url
                .host_str()
                .ok_or_else(|| Error::transport(GuardedTransportError::MissingHost))?;
            let port = url
                .port_or_known_default()
                .ok_or_else(|| Error::transport(GuardedTransportError::MissingPort))?;
            let addrs = self
                .resolve_and_validate(scheme, host, port)
                .await
                .map_err(Error::transport)?;
            let tcp = connect_any(&addrs).await.map_err(|source| {
                Error::transport(GuardedTransportError::Connect {
                    host: host.to_string(),
                    source,
                })
            })?;
            let connector = match scheme {
                "wss" => Connector::Rustls(self.tls_config().map_err(Error::transport)?),
                "ws" => Connector::Plain,
                _ => unreachable!("scheme checked above"),
            };
            let (socket, _response) =
                client_async_tls_with_config(url.as_str(), tcp, None, Some(connector))
                    .await
                    .map_err(|error| {
                        Error::transport(GuardedTransportError::WebSocket(error.to_string()))
                    })?;
            let (sink, stream) = socket.split();
            let sink = GuardedSink(Box::pin(sink));
            let stream = stream.map(|item| {
                item.map(from_tungstenite).map_err(|error| {
                    Error::transport(GuardedTransportError::WebSocket(error.to_string()))
                })
            });
            Ok((
                Box::pin(sink) as WebSocketSink,
                Box::pin(stream) as WebSocketStream,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::{SinkExt, StreamExt};
    #[derive(Debug)]
    struct StaticResolver(Vec<SocketAddr>);

    impl HostResolver for StaticResolver {
        fn resolve<'a>(
            &'a self,
            _host: &'a str,
            _port: u16,
        ) -> BoxFuture<'a, io::Result<Vec<SocketAddr>>> {
            let addrs = self.0.clone();
            Box::pin(async move { Ok(addrs) })
        }
    }

    fn transport(addrs: Vec<SocketAddr>, allow_loopback: bool) -> GuardedWebsocketTransport {
        GuardedWebsocketTransport::with_resolver(Arc::new(StaticResolver(addrs)), allow_loopback)
    }

    #[tokio::test]
    async fn public_dns_answer_is_accepted_and_private_is_refused() {
        let public: SocketAddr = "93.184.216.34:443".parse().unwrap();
        let accepted = transport(vec![public], false)
            .resolve_and_validate("wss", "relay.example", 443)
            .await
            .expect("public address");
        assert_eq!(accepted, vec![public]);

        let private: SocketAddr = "127.0.0.1:443".parse().unwrap();
        let error = transport(vec![public, private], false)
            .resolve_and_validate("wss", "relay.example", 443)
            .await
            .expect_err("mixed answer must fail closed");
        assert!(error.to_string().contains("non-public"), "{error}");
    }

    #[tokio::test]
    async fn loopback_wss_requires_the_explicit_test_flag() {
        let loopback: SocketAddr = "127.0.0.1:443".parse().unwrap();
        assert!(
            transport(vec![loopback], false)
                .resolve_and_validate("wss", "relay.example", 443)
                .await
                .is_err()
        );
        assert!(
            transport(vec![loopback], true)
                .resolve_and_validate("wss", "relay.example", 443)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn ws_is_loopback_only() {
        let loopback: SocketAddr = "127.0.0.1:80".parse().unwrap();
        assert!(
            transport(vec![loopback], false)
                .resolve_and_validate("ws", "localhost", 80)
                .await
                .is_ok()
        );

        let public: SocketAddr = "93.184.216.34:80".parse().unwrap();
        assert!(
            transport(vec![public], false)
                .resolve_and_validate("ws", "relay.example", 80)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn rebinding_hostname_is_refused_before_connect() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let port = listener.local_addr().expect("local addr").port();
        let transport = transport(vec![SocketAddr::from(([127, 0, 0, 1], port))], false);
        let url = url::Url::parse(&format!("wss://rebind.example:{port}")).unwrap();

        let connect = transport.connect(&url, None);
        let error = match connect.await {
            Err(error) => error,
            Ok(_) => panic!("rebinding address must be refused"),
        };
        assert!(
            error.to_string().contains("non-public"),
            "unexpected error: {error}"
        );

        // The guard rejects before any TCP connection. A short accept timeout
        // proves no connection reached the listener.
        let accepted =
            tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept()).await;
        assert!(accepted.is_err(), "a connection reached the listener");
    }

    #[tokio::test]
    async fn tls_sni_and_websocket_messages_survive_a_pinned_connection() {
        use std::path::PathBuf;
        use tungstenite::handshake::server::{Callback, ErrorResponse, Request, Response};

        struct ExpectedHost(u16);

        impl Callback for ExpectedHost {
            fn on_request(
                self,
                request: &Request,
                response: Response,
            ) -> Result<Response, ErrorResponse> {
                assert_eq!(
                    request.headers().get("host").unwrap().to_str().unwrap(),
                    format!("relay.example:{}", self.0)
                );
                Ok(response)
            }
        }

        let fixture =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/nostr-transport");
        let ca = std::fs::read(fixture.join("ca.crt")).expect("CA fixture");
        let cert = std::fs::read(fixture.join("server.crt")).expect("server cert");
        let key = std::fs::read(fixture.join("server.key")).expect("server key");

        use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};

        let mut roots = tokio_rustls::rustls::RootCertStore::empty();
        roots.add_parsable_certificates(
            CertificateDer::pem_slice_iter(&ca).map(|c| c.expect("valid CA PEM")),
        );
        let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
        let tls = Arc::new(
            tokio_rustls::rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let certs = CertificateDer::pem_slice_iter(&cert)
                .map(|c| c.expect("valid server cert PEM"))
                .collect();
            let key = PrivateKeyDer::from_pem_slice(&key).expect("valid server key PEM");
            let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
            let config = Arc::new(
                tokio_rustls::rustls::ServerConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(certs, key)
                    .unwrap(),
            );
            let acceptor = tokio_rustls::TlsAcceptor::from(config);
            let (tcp, _) = listener.accept().await.unwrap();
            let tls = acceptor.accept(tcp).await.unwrap();
            assert_eq!(tls.get_ref().1.server_name(), Some("relay.example"));
            let mut ws = tokio_tungstenite::accept_hdr_async(tls, ExpectedHost(port))
                .await
                .unwrap();
            ws.send(tungstenite::Message::Text("ping".into()))
                .await
                .unwrap();
            let received = ws.next().await.unwrap().unwrap();
            assert_eq!(received, tungstenite::Message::Text("pong".into()));
        });

        let transport = GuardedWebsocketTransport::with_tls_config(
            Arc::new(StaticResolver(vec![SocketAddr::from((
                [127, 0, 0, 1],
                port,
            ))])),
            true,
            tls,
        );
        let url = url::Url::parse(&format!("wss://relay.example:{port}")).unwrap();
        let (mut sink, mut stream) = transport.connect(&url, None).await.expect("TLS connect");
        assert_eq!(
            stream.next().await.unwrap().unwrap(),
            Message::Text("ping".to_string())
        );
        sink.send(Message::Text("pong".to_string()))
            .await
            .expect("send");
        server.await.unwrap();
    }
}
