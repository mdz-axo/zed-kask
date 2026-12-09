//! Shared loopback-listener plumbing for the sidecar MCP servers
//! (`hkask-mcp-nostr-relay`, `hkask-mcp-nostr-blossom`). Both front an
//! identical loopback HTTP surface — bind on 127.0.0.1, accept with a
//! transient-error backoff, bound concurrency — and previously carried
//! byte-identical copies (audit S-04). Announcement semantics live in
//! `loopback_announcement`; this module is only the socket mechanics.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

use crate::loopback_announcement::{AnnouncementGuard, announce_loopback_listener};

/// Cap on concurrent connections each sidecar holds open. One loopback
/// sidecar per operator session; a burst beyond this sheds connections
/// rather than growing without bound.
pub const MAX_PENDING_CONNECTIONS: usize = 128;

/// Backoff after a transient `accept` error before retrying the loop.
const TRANSIENT_ACCEPT_BACKOFF: std::time::Duration = std::time::Duration::from_millis(50);

/// Bind a loopback-only TCP listener. Port 0 asks the OS for a free port.
pub async fn bind_loopback(port: u16) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener =
        TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)).await?;
    let address = listener.local_addr()?;
    Ok((listener, address))
}

/// How a sidecar's loopback listener ended up at startup.
#[derive(Debug, Clone)]
pub enum ListenerState {
    /// Accepting connections at this address.
    Listening(SocketAddr),
    /// Not accepting connections; the reason is the bind error.
    Down(String),
}

impl ListenerState {
    #[must_use]
    pub fn address(&self) -> Option<SocketAddr> {
        match self {
            Self::Listening(address) => Some(*address),
            Self::Down(_) => None,
        }
    }
}

/// Publish a sidecar's listener address, or withdraw it when the listener is
/// down. The scheme is the only per-sidecar difference (`ws` vs `http`).
pub fn announce_listener(
    listener: &ListenerState,
    scheme: &str,
    path: &Path,
) -> std::io::Result<AnnouncementGuard> {
    announce_loopback_listener(listener.address(), scheme, path)
}

/// Whether an accept error is transient and the accept loop should back off
/// and retry (resource-exhaustion included); anything else is fatal to the
/// listener.
pub fn is_transient_accept_error(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::TimedOut
    ) || matches!(error.raw_os_error(), Some(23 | 24))
}

/// Accept loopback connections until the listener fails, handing each
/// accepted socket to `handler` under the shared concurrency bound.
///
/// The sidecar-specific protocol work lives entirely in `handler`; this
/// function owns the common transient-error backoff, semaphore, and task
/// lifecycle.
pub async fn serve_loopback<H, Fut>(listener: TcpListener, label: &'static str, handler: Arc<H>)
where
    H: Fn(TcpStream, SocketAddr) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let pending_sem = Arc::new(Semaphore::new(MAX_PENDING_CONNECTIONS));
    loop {
        let (socket, remote) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) if is_transient_accept_error(&error) => {
                tracing::warn!(%error, "{label} transient accept error; backing off");
                tokio::time::sleep(TRANSIENT_ACCEPT_BACKOFF).await;
                continue;
            }
            Err(error) => {
                tracing::error!(%error, "{label} listener stopped accepting connections");
                return;
            }
        };
        let Ok(permit) = Arc::clone(&pending_sem).try_acquire_owned() else {
            drop(socket);
            continue;
        };
        let handler = Arc::clone(&handler);
        tokio::spawn(async move {
            let _permit = permit;
            handler(socket, remote).await;
        });
    }
}
