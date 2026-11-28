//! MCP control-plane server and shared state for `hkask-mcp-nostr-grasp`.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use hkask_ipc_wire::nostr_wire::{LocalGraspAnnouncement, local_grasp_announcement_path};
use hkask_mcp_server::server::{McpToolError, execute_tool};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::{Config, parse_pubkey};
use crate::storage::RepoStore;

pub const DEFAULT_LIST_REPOS: usize = 50;
pub const MAX_LIST_REPOS: usize = 200;
pub const DEFAULT_LOG_DECISIONS: usize = 50;
pub const DECISION_LOG_CAPACITY: usize = 200;

/// What a reader of this sidecar's output must know about its access control.
pub const ACCESS_LIMITS: [&str; 5] = [
    "The HTTP listener is bound to loopback (127.0.0.1). Any local OS process can clone/fetch repositories or push to allowlisted <npub>/<repo>.git paths over loopback.",
    "Requests carrying an Origin header are refused (403 Forbidden), and requests with a Host header other than loopback or the configured public_base_url host are refused.",
    "Push requests (git-receive-pack) arriving via a non-loopback public Host header are refused (403 Forbidden) unless verified NIP-34 authorization is enabled — preventing unauthenticated public-internet writes.",
    "Repositories are stored as standard unencrypted bare Git repositories on disk under {data_dir}/mcp/nostr-grasp/repos/ and subject to the configured max_bytes quota.",
    "This server holds no Nostr secret key and receives zero credentials via launch environment. Its MCP tools are strictly read-only.",
];

#[derive(Debug, Clone)]
pub enum ListenerState {
    Listening(SocketAddr),
    Down(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Decision {
    pub at: Option<u64>,
    pub method: String,
    pub path: String,
    pub host_class: &'static str,
    pub status: u16,
    pub outcome: String,
}

#[derive(Debug)]
pub struct GraspState {
    pub store: Arc<RepoStore>,
    pub config: Config,
    pub repos_dir: PathBuf,
    pub listener: ListenerState,
    decisions: Mutex<VecDeque<Decision>>,
}

impl GraspState {
    pub fn new(
        store: Arc<RepoStore>,
        config: Config,
        repos_dir: PathBuf,
        listener: ListenerState,
    ) -> Self {
        Self {
            store,
            config,
            repos_dir,
            listener,
            decisions: Mutex::new(VecDeque::with_capacity(DECISION_LOG_CAPACITY)),
        }
    }

    pub fn record_decision(
        &self,
        method: &str,
        path: &str,
        host_class: &'static str,
        status: u16,
        outcome: impl Into<String>,
    ) {
        let decision = Decision {
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| d.as_secs()),
            method: method.to_string(),
            path: path.to_string(),
            host_class,
            status,
            outcome: outcome.into(),
        };
        let mut guard = self
            .decisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.len() == DECISION_LOG_CAPACITY {
            guard.pop_front();
        }
        guard.push_back(decision);
    }

    pub fn recent_decisions(&self, limit: usize) -> Vec<Decision> {
        let guard = self
            .decisions
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.iter().rev().take(limit).cloned().collect()
    }
}

pub struct AnnouncementGuard {
    path: Option<PathBuf>,
}

impl AnnouncementGuard {
    pub fn empty() -> Self {
        Self { path: None }
    }
}

impl Drop for AnnouncementGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn default_announcement_path() -> PathBuf {
    hkask_types::agent_paths::resolve_under_data_dir(&local_grasp_announcement_path())
}

pub fn announce_listener(
    listener: &ListenerState,
    path: &Path,
) -> std::io::Result<AnnouncementGuard> {
    let ListenerState::Listening(addr) = listener else {
        return Ok(AnnouncementGuard::empty());
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = LocalGraspAnnouncement {
        address: format!("http://{addr}"),
    };
    let serialized = serde_json::to_string_pretty(&payload)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    std::fs::write(path, serialized)?;
    Ok(AnnouncementGuard {
        path: Some(path.to_path_buf()),
    })
}

hkask_mcp_server::mcp_server!(
    pub struct NostrGraspServer {
        pub state: Arc<GraspState>,
    } = crate::ontology::annotate
);

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusRequest {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListReposRequest {
    /// Optional author filter (`npub` or 64-character hex public key).
    pub author: Option<String>,
    /// Maximum repositories to return, newest first (default 50, maximum 200).
    pub limit: Option<u32>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogRequest {
    /// Maximum decisions to return, newest first (default 50, maximum 200).
    pub limit: Option<u32>,
}

#[tool_router(router = nostr_grasp_router, vis = "pub")]
impl NostrGraspServer {
    #[tool(
        description = "Report the local Grasp Git-Smart-HTTP sidecar's state: HTTP listener address, repository count, disk usage, configured quota, optional public_base_url, allowlisted author count, and access limits."
    )]
    pub async fn nostr_grasp_status(
        &self,
        Parameters(_req): Parameters<StatusRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_grasp_status", async {
            let repos = self.state.store.list_repos(None, usize::MAX);
            let total_bytes = self.state.store.total_bytes();
            let listener = match &self.state.listener {
                ListenerState::Listening(addr) => json!({
                    "state": "listening",
                    "address": format!("http://{addr}"),
                }),
                ListenerState::Down(reason) => json!({
                    "state": "down",
                    "reason": reason,
                }),
            };
            Ok(json!({
                "listener": listener,
                "store": {
                    "repos_dir": self.state.repos_dir.display().to_string(),
                    "repo_count": repos.len(),
                    "total_bytes": total_bytes,
                    "quota_bytes": self.state.config.max_bytes,
                },
                "public_base_url": self.state.config.public_base_url,
                "allowed_author_count": self.state.config.allowed_authors.len(),
                "refused": self.state.config.refused,
                "access_limits": ACCESS_LIMITS,
            }))
        })
        .await
    }

    #[tool(
        description = "List bare Git repositories hosted by the local Grasp sidecar, newest-modified first, optionally filtered by owning author (npub or 64-character hex). Read-only; changes nothing."
    )]
    pub async fn nostr_grasp_list(
        &self,
        Parameters(req): Parameters<ListReposRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_grasp_list", async move {
            let limit = match req.limit {
                None => DEFAULT_LIST_REPOS,
                Some(0) => {
                    return Err(McpToolError::invalid_argument("limit must be at least 1"));
                }
                Some(n) if (n as usize) > MAX_LIST_REPOS => {
                    return Err(McpToolError::invalid_argument(format!(
                        "limit {n} exceeds maximum {MAX_LIST_REPOS}"
                    )));
                }
                Some(n) => n as usize,
            };
            let author_filter = match req.author.as_deref() {
                None => None,
                Some(raw) => Some(parse_pubkey(raw).ok_or_else(|| {
                    McpToolError::invalid_argument(
                        "author must be a valid npub or 64-character hex public key",
                    )
                })?),
            };
            let repos = self.state.store.list_repos(author_filter, limit);
            Ok(json!({
                "count": repos.len(),
                "repositories": repos,
            }))
        })
        .await
    }

    #[tool(
        description = "Read the local Grasp sidecar's recent HTTP admission, clone, and push decisions, newest first (up to 200 kept in memory). Read-only; changes nothing."
    )]
    pub async fn nostr_grasp_log(
        &self,
        Parameters(req): Parameters<LogRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "nostr_grasp_log", async move {
            let limit = match req.limit {
                None => DEFAULT_LOG_DECISIONS,
                Some(0) => {
                    return Err(McpToolError::invalid_argument("limit must be at least 1"));
                }
                Some(n) if (n as usize) > DECISION_LOG_CAPACITY => {
                    return Err(McpToolError::invalid_argument(format!(
                        "limit {n} exceeds maximum {DECISION_LOG_CAPACITY}"
                    )));
                }
                Some(n) => n as usize,
            };
            let decisions = self.state.recent_decisions(limit);
            Ok(json!({
                "count": decisions.len(),
                "decisions": decisions,
            }))
        })
        .await
    }
}

#[tool_handler(router = Self::nostr_grasp_router())]
impl rmcp::ServerHandler for NostrGraspServer {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "hkask-mcp-nostr-grasp",
            env!("CARGO_PKG_VERSION"),
        ))
    }
}
