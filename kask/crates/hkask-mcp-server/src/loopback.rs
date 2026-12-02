//! Shared loopback-listener plumbing for the sidecar MCP servers
//! (`hkask-mcp-nostr-relay`, `hkask-mcp-nostr-blossom`). Both front an
//! identical loopback HTTP surface — bind on 127.0.0.1, accept with a
//! transient-error backoff, bound concurrency — and previously carried
//! byte-identical copies (audit S-04). Announcement semantics live in
//! `loopback_announcement`; this module is only the socket mechanics.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use tokio::net::TcpListener;

/// Cap on concurrent connections each sidecar holds open. One loopback
/// sidecar per operator session; a burst beyond this sheds connections
/// rather than growing without bound.
pub const MAX_PENDING_CONNECTIONS: usize = 128;

/// Bind a loopback-only TCP listener. Port 0 asks the OS for a free port.
pub async fn bind_loopback(port: u16) -> std::io::Result<(TcpListener, SocketAddr)> {
    let listener =
        TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)).await?;
    let address = listener.local_addr()?;
    Ok((listener, address))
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
