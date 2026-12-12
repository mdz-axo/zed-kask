//! Loopback listener announcement guard shared by loopback-listening MCP
//! sidecars (`hkask-mcp-nostr-relay`, `hkask-mcp-nostr-blossom`).
//!
//! Writes `{"address":"<scheme>://127.0.0.1:<port>"}` atomically beside the
//! target path, refuses to clobber an actively accepting listener owned by
//! another process, and withdraws the file on drop only if it still names the
//! address this process announced.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Connect deadline for the liveness probe that decides whether an existing
/// loopback listener owns the announced address.
const LOOPBACK_LIVENESS_CONNECT_TIMEOUT: Duration = Duration::from_millis(200);

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Serialize the live-listener check and the write+rename across processes.
/// Without this, two starters can both pass the check and clobber each
/// other's staging file or overwrite a live announcement.
fn lock_announcement(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    file.lock()?;
    Ok(file)
}

fn staging_path(path: &Path) -> PathBuf {
    let sequence = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
    path.with_extension(format!("json.new.{}.{}", std::process::id(), sequence))
}

#[derive(Debug, Serialize, Deserialize)]
struct LoopbackAnnouncement {
    address: String,
}

/// Withdraws this process's `listener.json` announcement on clean shutdown if
/// the file still names the address this process wrote. Non-owning guards
/// (returned when another live listener already owned `listener.json`, or when
/// this listener was down) leave the file untouched.
#[must_use = "dropping the guard withdraws this server's listener.json announcement"]
pub struct AnnouncementGuard {
    owned: Option<(PathBuf, String, String)>,
}

impl AnnouncementGuard {
    /// A guard that owns no announcement file.
    #[must_use]
    pub fn empty() -> Self {
        Self { owned: None }
    }
}

impl Drop for AnnouncementGuard {
    fn drop(&mut self) {
        let Some((path, scheme, expected_address)) = self.owned.take() else {
            return;
        };
        if read_announced_loopback(&path, &scheme)
            .as_ref()
            .map(|(raw, _)| raw.as_str())
            == Some(expected_address.as_str())
        {
            let _ = std::fs::remove_file(&path);
        }
    }
}

fn read_announced_loopback(path: &Path, scheme: &str) -> Option<(String, SocketAddr)> {
    let text = std::fs::read_to_string(path).ok()?;
    let announcement: LoopbackAnnouncement = serde_json::from_str(&text).ok()?;
    let prefix = format!("{scheme}://");
    let host_port = announcement.address.strip_prefix(&prefix)?;
    let addr: SocketAddr = host_port.parse().ok()?;
    if addr.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) || addr.port() == 0 {
        return None;
    }
    Some((announcement.address, addr))
}

fn loopback_listener_is_live(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, LOOPBACK_LIVENESS_CONNECT_TIMEOUT).is_ok()
}

/// Publish or withdraw a loopback listener announcement at `path`.
///
/// - When `address` is `Some(addr)`, writes `{"address":"<scheme>://<addr>"}`
///   atomically unless `path` already names a different live loopback listener.
/// - When `address` is `None` (listener down), removes any stale announcement
///   from a dead run while preserving a live announcement owned by another
///   process.
pub fn announce_loopback_listener(
    address: Option<SocketAddr>,
    scheme: &str,
    path: &Path,
) -> std::io::Result<AnnouncementGuard> {
    let _announcement_lock = lock_announcement(path)?;
    match address {
        Some(address) => {
            if let Some((_, existing_addr)) = read_announced_loopback(path, scheme)
                && existing_addr != address
                && loopback_listener_is_live(existing_addr)
            {
                return Ok(AnnouncementGuard::empty());
            }
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let address_text = format!("{scheme}://{address}");
            let announcement = LoopbackAnnouncement {
                address: address_text.clone(),
            };
            let text = serde_json::to_string(&announcement).map_err(std::io::Error::other)?;
            let staging = staging_path(path);
            std::fs::write(&staging, text)?;
            std::fs::rename(&staging, path)?;
            Ok(AnnouncementGuard {
                owned: Some((path.to_path_buf(), scheme.to_string(), address_text)),
            })
        }
        None => {
            if let Some((_, existing_addr)) = read_announced_loopback(path, scheme)
                && loopback_listener_is_live(existing_addr)
            {
                return Ok(AnnouncementGuard::empty());
            }
            match std::fs::remove_file(path) {
                Ok(()) => Ok(AnnouncementGuard::empty()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Ok(AnnouncementGuard::empty())
                }
                Err(error) => Err(error),
            }
        }
    }
}
