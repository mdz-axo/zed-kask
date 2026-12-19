//! Managed Git-Nostr operation MCP surface.

use crate::StringResult;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use hkask_mcp_nostr_client::config::Config;
use hkask_mcp_nostr_client::server::NostrClientServer;
use hkask_mcp_server::server::{McpToolError, execute_tool};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::engine::{Engine, RuntimeSettings};
use crate::nostr::Nostr;
use crate::store::{OperationRecord, OperationState, OperationStore};

#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationRequest {
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub repository: Option<String>,
    #[serde(default)]
    pub directory: Option<String>,
    #[serde(default)]
    pub remote: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub remote_branch: Option<String>,
    #[serde(default)]
    pub refspec: Option<String>,
    #[serde(default)]
    pub force: Option<bool>,
    #[serde(default)]
    pub set_upstream: Option<bool>,
    #[serde(default)]
    pub rebase: Option<bool>,
    #[serde(default)]
    pub push_url: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    /// Hosting access token. Redacted from the durable record.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub destination: Option<String>,
    #[serde(default)]
    pub subject: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub merge_base: Option<String>,
    #[serde(default)]
    pub nevent: Option<String>,
    #[serde(default)]
    pub range: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub target_dir: Option<String>,
    #[serde(default)]
    pub visibility: Option<String>,
    #[serde(default)]
    pub clone_urls: Option<Vec<String>>,
    #[serde(default)]
    pub web_urls: Option<Vec<String>>,
    #[serde(default)]
    pub maintainers: Option<Vec<String>>,
    #[serde(default)]
    pub hashtags: Option<Vec<String>>,
    #[serde(default)]
    pub upstream_fork: Option<String>,
    #[serde(default)]
    pub earliest_unique_commit: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

impl OperationRequest {
    fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    fn repo_path_for_status(&self) -> PathBuf {
        self.repo_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .or_else(|| {
                self.directory
                    .as_deref()
                    .filter(|path| !path.trim().is_empty())
            })
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    }

    fn repo_key(&self) -> String {
        self.repo_path
            .clone()
            .or_else(|| self.directory.clone())
            .or_else(|| self.repository.clone())
            .unwrap_or_else(|| "global".to_string())
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationListRequest {
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationIdRequest {
    pub operation_id: String,
}

pub struct OperationRunner {
    engine: Arc<Engine>,
    repo_locks: RepoLockMap,
    cancels: Arc<Mutex<HashMap<String, CancellationToken>>>,
}

/// Per-repository semaphores with bounded lifetime. Entries are removed when
/// their last holder leaves, so a long-lived server does not retain a key for
/// every repository it ever touched.
#[derive(Clone, Default)]
struct RepoLockMap {
    locks: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
}

struct RepoLock {
    locks: Arc<Mutex<HashMap<String, Arc<Semaphore>>>>,
    key: String,
    semaphore: Arc<Semaphore>,
}

impl RepoLockMap {
    fn acquire(&self, key: &str) -> RepoLock {
        let semaphore = self
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.to_string())
            .or_insert_with(|| Arc::new(Semaphore::new(1)))
            .clone();
        RepoLock {
            locks: Arc::clone(&self.locks),
            key: key.to_string(),
            semaphore,
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

impl RepoLock {
    async fn acquire(
        &self,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, tokio::sync::AcquireError> {
        self.semaphore.clone().acquire_owned().await
    }
}

impl Drop for RepoLock {
    fn drop(&mut self) {
        let mut locks = self.locks.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(current) = locks.get(&self.key) else {
            return;
        };
        if !Arc::ptr_eq(current, &self.semaphore) {
            // A different semaphore replaced this entry; leave it alone.
            return;
        }
        // Map + this guard are the only remaining owners: no other holder can
        // appear while the map lock is held, so the entry is safe to remove.
        if Arc::strong_count(&self.semaphore) == 2 {
            locks.remove(&self.key);
        }
    }
}

impl OperationRunner {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            engine,
            repo_locks: RepoLockMap::default(),
            cancels: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn repo_lock(&self, key: &str) -> RepoLock {
        self.repo_locks.acquire(key)
    }

    pub fn enqueue(
        &self,
        kind: &str,
        request: OperationRequest,
        idempotency_key: Option<String>,
    ) -> StringResult<OperationRecord> {
        if let Some(key) = &idempotency_key {
            if let Some(existing) = self.engine.store.find_by_idempotency_key(key) {
                return Ok(existing);
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut record = OperationRecord::new(
            id.clone(),
            kind,
            request.repo_key(),
            request.value(),
            idempotency_key,
        );
        record.repo_path = request.repo_path.clone();
        record.repository = request.repository.clone();
        record.visibility = request.visibility.clone();
        let record = self
            .engine
            .store
            .insert(record)
            .map_err(|error| error.to_string())?;
        let token = CancellationToken::new();
        self.cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), token.clone());
        let repo_lock = self.repo_lock(&record.repo_key);
        let engine = self.engine.clone();
        let cancels = self.cancels.clone();
        let request_value = request.value();
        let task_id = id;
        tokio::spawn(async move {
            let permit = tokio::select! {
                _ = token.cancelled() => {
                    engine.store.update_logged(&task_id, |record| {
                        record.state = OperationState::Cancelled;
                        record.finished_at = Some(hkask_types::time::now_rfc3339());
                        record.push_progress("cancelled while queued");
                    });
                    cancels
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&task_id);
                    return;
                }
                permit = repo_lock.acquire() => permit,
            };
            let Ok(_permit) = permit else {
                return;
            };
            tokio::select! {
                _ = token.cancelled() => {
                    engine.store.update_logged(&task_id, |record| {
                        record.state = OperationState::Cancelled;
                        record.finished_at = Some(hkask_types::time::now_rfc3339());
                        record.push_progress("cancelled");
                    });
                }
                _ = engine.execute(&task_id, request_value, token.clone()) => {}
            }
            cancels
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&task_id);
        });
        Ok(record)
    }

    pub fn cancel(&self, id: &str) -> StringResult<OperationRecord> {
        let record = self
            .engine
            .store
            .get(id)
            .ok_or_else(|| format!("operation not found: {id}"))?;
        if record.state.is_terminal() {
            return Err(format!(
                "operation {id} is already {}",
                record.state.as_str()
            ));
        }
        if let Some(token) = self
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
        {
            token.cancel();
        }
        self.engine
            .store
            .update(id, |record| {
                record.cancel_requested = true;
                record.push_progress("cancellation requested");
            })
            .map_err(|error| error.to_string())
    }

    pub fn retry(&self, id: &str) -> StringResult<OperationRecord> {
        let previous = self
            .engine
            .store
            .get(id)
            .ok_or_else(|| format!("operation not found: {id}"))?;
        if previous.kind == "login" {
            return Err(
                "hosting login cannot be retried from a redacted receipt; run login again"
                    .to_string(),
            );
        }
        if !matches!(
            previous.state,
            OperationState::Failed | OperationState::Cancelled | OperationState::Reconciling
        ) {
            return Err(format!(
                "operation {} is {}; only failed, cancelled, or reconciling operations can be retried",
                previous.id,
                previous.state.as_str()
            ));
        }
        let request: OperationRequest = serde_json::from_value(previous.request.clone())
            .map_err(|error| format!("stored operation request cannot be replayed: {error}"))?;
        let record = self.enqueue(
            &previous.kind,
            request,
            Some(format!("{}:retry:{}", previous.id, uuid::Uuid::new_v4())),
        )?;
        self.engine
            .store
            .update(&record.id, |stored| {
                stored.retry_of = Some(previous.id.clone());
                stored.push_progress(format!("retry of {}", previous.id));
            })
            .map_err(|error| error.to_string())?;
        self.engine
            .store
            .get(&record.id)
            .ok_or_else(|| "retry record disappeared".to_string())
    }
}

pub struct GitNostrServer {
    pub webid: hkask_types::WebID,
    pub runner: Arc<OperationRunner>,
}

impl hkask_mcp_server::server::ToolContext for GitNostrServer {}

fn operation_json(record: &OperationRecord) -> Value {
    serde_json::to_value(record).unwrap_or(Value::Null)
}

fn accepted(record: &OperationRecord) -> Value {
    json!({
        "operation_id": record.id,
        "state": record.state,
        "kind": record.kind,
        "repo_key": record.repo_key,
    })
}

fn require(value: &Option<String>, name: &str) -> Result<(), McpToolError> {
    match value.as_deref().map(str::trim) {
        Some(value) if !value.is_empty() => Ok(()),
        _ => Err(McpToolError::invalid_argument(format!(
            "{name} is required"
        ))),
    }
}

#[tool_router(router = git_nostr_router, vis = "pub(crate)")]
impl GitNostrServer {
    #[tool(
        description = "List managed Git-Nostr operations newest-first with durable state, stages, event ids, relay outcomes, and redacted receipts. Optionally filter by state (queued/running/succeeded/failed/cancelled/reconciling)."
    )]
    pub async fn git_nostr_operation_list(
        &self,
        Parameters(request): Parameters<OperationListRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_operation_list", async {
            let limit = request.limit.unwrap_or(50).clamp(1, 200) as usize;
            let state = request
                .state
                .as_deref()
                .map(str::trim)
                .filter(|state| !state.is_empty());
            let operations: Vec<Value> = self
                .runner
                .engine
                .store
                .list()
                .into_iter()
                .filter(|record| state.is_none_or(|state| record.state.as_str() == state))
                .take(limit)
                .map(|record| operation_json(&record))
                .collect();
            Ok(json!({"operations": operations, "count": operations.len()}))
        })
        .await
    }

    #[tool(
        description = "Read one managed Git-Nostr operation: state, progress, per-stage outcomes (object push, ref-state, PR revision, announcement, patch), event ids, per-relay outcomes, read-back, and redacted error/receipt."
    )]
    pub async fn git_nostr_operation_status(
        &self,
        Parameters(request): Parameters<OperationIdRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_operation_status", async {
            let record = self
                .runner
                .engine
                .store
                .get(&request.operation_id)
                .ok_or_else(|| {
                    McpToolError::invalid_argument(format!(
                        "operation not found: {}",
                        request.operation_id
                    ))
                })?;
            Ok(operation_json(&record))
        })
        .await
    }

    #[tool(
        description = "Cancel a queued or running Git-Nostr operation. Cancellation kills the supervised Git child; completed stages remain in the durable receipt and are never replayed."
    )]
    pub async fn git_nostr_operation_cancel(
        &self,
        Parameters(request): Parameters<OperationIdRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_operation_cancel", async {
            let record = self
                .runner
                .cancel(&request.operation_id)
                .map_err(McpToolError::invalid_argument)?;
            Ok(operation_json(&record))
        })
        .await
    }

    #[tool(
        description = "Retry a Git-Nostr operation safely. The retry is a new durable operation linked to the original; it re-checks remote/ref state before repeating side effects. Login cannot be retried from a redacted receipt."
    )]
    pub async fn git_nostr_operation_retry(
        &self,
        Parameters(request): Parameters<OperationIdRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_operation_retry", async {
            let record = self
                .runner
                .retry(&request.operation_id)
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Return the durable redacted receipt for one Git-Nostr operation (the same record as status, named for receipt consumers)."
    )]
    pub async fn git_nostr_operation_receipt(
        &self,
        Parameters(request): Parameters<OperationIdRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_operation_receipt", async {
            let record = self
                .runner
                .engine
                .store
                .get(&request.operation_id)
                .ok_or_else(|| {
                    McpToolError::invalid_argument(format!(
                        "operation not found: {}",
                        request.operation_id
                    ))
                })?;
            Ok(operation_json(&record))
        })
        .await
    }

    #[tool(
        description = "Report the active repository's Git-Nostr coordinate, backing object store, visibility, and relay scope without contacting a relay."
    )]
    pub async fn git_nostr_repository_status(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_repository_status", async {
            let repo_path = request.repo_path_for_status();
            let git = crate::git::Git::new(&repo_path);
            let remote_url = git.config_get("remote.origin.url").await.ok().flatten();
            let push_url = git.remote_url("origin", true).await.ok();
            let coordinate = remote_url.as_deref().and_then(|url| {
                hkask_git_nostr::parse_nostr_remote(url)
                    .ok()
                    .and_then(|parsed| match parsed {
                        hkask_git_nostr::NostrRemoteRef::Named {
                            owner: hkask_git_nostr::NostrRemoteOwner::Npub { pubkey_hex, .. },
                            identifier,
                            ..
                        } => hkask_git_nostr::RepositoryCoordinate::new(&pubkey_hex, &identifier)
                            .ok()
                            .map(|coordinate| coordinate.as_str().to_string()),
                        _ => None,
                    })
            });
            Ok(json!({
                "repo_path": repo_path,
                "remote_url": remote_url.as_deref().map(crate::store::redact_url_userinfo),
                "push_url": push_url.as_deref().map(crate::store::redact_url_userinfo),
                "coordinate": coordinate,
                "visibility": self.runner.engine.settings.visibility_label,
            }))
        })
        .await
    }

    #[tool(
        description = "Clone a nostr:// repository: resolve the verified announcement, clone the advertised object store, and configure repository-local insteadOf/pushInsteadOf so ordinary Git uses the object store while the Nostr URL remains the identity."
    )]
    pub async fn git_nostr_clone(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_clone", async {
            require(&request.repository, "repository")?;
            require(&request.directory, "directory")?;
            let record = self
                .runner
                .enqueue("clone", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(description = "Fetch a Nostr repository through its configured object store.")]
    pub async fn git_nostr_fetch(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_fetch", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("fetch", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(description = "Pull a Nostr repository through its configured object store.")]
    pub async fn git_nostr_pull(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_pull", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("pull", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Push a Nostr repository: Git objects to the backing object store, then signed NIP-34 ref-state and any associated PR revisions. Records object push, ref-state, and PR revision as separate stages; partial publication becomes reconciling, never a generic success."
    )]
    pub async fn git_nostr_push(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_push", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("push", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Managed hosting login for github, gitlab, or custom. Validates the token and stores it in the user's Git credential helper; the token is redacted from the operation record and never used as a Nostr signing key."
    )]
    pub async fn git_nostr_login(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_login", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.token, "token")?;
            let record = self
                .runner
                .enqueue("login", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Announce an existing repository (git nostr init): publish kind 30617 and point origin at the nostr:// coordinate while preserving any distinct push URL through local pushInsteadOf config."
    )]
    pub async fn git_nostr_init(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_init", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.repo_id, "repo_id")?;
            let record = self
                .runner
                .enqueue("init", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Create and announce a repository (git nostr create): provision the selected backing object store (GitHub, GitLab, or custom/self-hosted), initialize the local repository, publish kind 30617, and configure origin."
    )]
    pub async fn git_nostr_create(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_create", async {
            require(&request.repo_id, "repo_id")?;
            require(&request.directory, "directory")?;
            let record = self
                .runner
                .enqueue("create", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Edit and republish the origin repository announcement (git nostr announce). Only the announcement author may update it."
    )]
    pub async fn git_nostr_announce(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_announce", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("announce", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Create or attach a personal fork (git nostr fork): provision the backing object store, seed the default branch, publish a fork announcement with an upstream link, and configure origin/upstream remotes."
    )]
    pub async fn git_nostr_fork(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_fork", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("fork", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Configure the local push URL for a Nostr origin (git nostr set-push-url) using repository-local url.<push>.pushInsteadOf entries; never mutates global Git config."
    )]
    pub async fn git_nostr_set_push_url(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_set_push_url", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.push_url, "push_url")?;
            let record = self
                .runner
                .enqueue(
                    "set_push_url",
                    request.clone(),
                    request.idempotency_key.clone(),
                )
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Open a NIP-34 pull request (git nostr pr open) from the current branch, verify the source clone URL advertises the tip, publish kind 1618, and store the local branch/PR association."
    )]
    pub async fn git_nostr_pr_open(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_pr_open", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("pr_open", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Publish the current branch to its associated pull requests (git nostr pr update), enforcing signer authorization and fast-forward rules unless force is set."
    )]
    pub async fn git_nostr_pr_update(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_pr_update", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue(
                    "pr_update",
                    request.clone(),
                    request.idempotency_key.clone(),
                )
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Check out a NIP-34 pull request (git nostr pr checkout) at its latest eligible revision and associate the new branch with the PR."
    )]
    pub async fn git_nostr_pr_checkout(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_pr_checkout", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.nevent, "nevent")?;
            let record = self
                .runner
                .enqueue(
                    "pr_checkout",
                    request.clone(),
                    request.idempotency_key.clone(),
                )
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Publish a commit range as a NIP-34 patch series (git nostr send-patch). Each patch is signed by the editor and reported per relay."
    )]
    pub async fn git_nostr_send_patch(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_send_patch", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.range, "range")?;
            let record = self
                .runner
                .enqueue(
                    "send_patch",
                    request.clone(),
                    request.idempotency_key.clone(),
                )
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Fetch and apply a NIP-34 patch series (git nostr am) by following signed reply links from the final patch to the root, then running git am."
    )]
    pub async fn git_nostr_am(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_am", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.nevent, "nevent")?;
            let record = self
                .runner
                .enqueue("am", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Mirror a repository's real Git object database to an independent bare object store with all refs and HEAD, copy Git-LFS objects when available, record submodules explicitly, retain Nostr/PR metadata, and verify with git fsck --full."
    )]
    pub async fn git_nostr_backup(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_backup", async {
            require(&request.repo_path, "repo_path")?;
            let record = self
                .runner
                .enqueue("backup", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }

    #[tool(
        description = "Check an independent object-store mirror's freshness against its source: compares all branch/tag tips and HEAD, reports missing, stale, and extra refs, and records the verification time. Read-only."
    )]
    pub async fn git_nostr_backup_status(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_backup_status", async {
            require(&request.repo_path, "repo_path")?;
            require(&request.backup_dir, "backup_dir")?;
            let value = self
                .runner
                .engine
                .backup_status(&request.value())
                .await
                .map_err(McpToolError::invalid_argument)?;
            Ok(value)
        })
        .await
    }

    #[tool(
        description = "Restore a repository from the independent object store into a fresh directory, verify refs/HEAD/object connectivity with git fsck --full, restore LFS objects when present, and reapply branch/PR associations. Never contacts GitHub."
    )]
    pub async fn git_nostr_restore(
        &self,
        Parameters(request): Parameters<OperationRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "git_nostr_restore", async {
            require(&request.backup_dir, "backup_dir")?;
            require(&request.target_dir, "target_dir")?;
            let record = self
                .runner
                .enqueue("restore", request.clone(), request.idempotency_key.clone())
                .map_err(McpToolError::invalid_argument)?;
            Ok(accepted(&record))
        })
        .await
    }
}

#[tool_handler(router = Self::git_nostr_router())]
impl rmcp::ServerHandler for GitNostrServer {}

pub async fn run() -> Result<(), hkask_mcp_server::McpError> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .ok();
    let config = Arc::new(Config::from_env());
    let client = Arc::new(NostrClientServer::new(hkask_types::WebID::new(), config));
    let store = Arc::new(
        OperationStore::open(OperationStore::default_path()).map_err(|error| {
            hkask_mcp_server::McpError::Infrastructure(hkask_types::InfrastructureError::Io(
                error.to_string(),
            ))
        })?,
    );
    let recovered = store.recover_interrupted().map_err(|error| {
        hkask_mcp_server::McpError::Infrastructure(hkask_types::InfrastructureError::Io(
            error.to_string(),
        ))
    })?;
    if recovered > 0 {
        tracing::warn!(
            recovered,
            "Git-Nostr operations require reconciliation after restart"
        );
    }
    let engine = Arc::new(Engine::new(
        Nostr::new(client),
        store,
        RuntimeSettings::from_env(),
    ));
    let runner = Arc::new(OperationRunner::new(engine));
    hkask_mcp_server::run_server(
        "hkask-mcp-git-nostr",
        env!("CARGO_PKG_VERSION"),
        move |ctx: hkask_mcp_server::ServerContext| {
            Ok(GitNostrServer {
                webid: ctx.webid,
                runner,
            })
        },
        Vec::new(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_lock_entries_are_reclaimed_after_the_last_holder() {
        let locks = RepoLockMap::default();
        let first = locks.acquire("repo");
        let second = locks.acquire("repo");
        assert_eq!(locks.len(), 1);
        drop(first);
        assert_eq!(locks.len(), 1, "the second holder keeps the entry");
        drop(second);
        assert_eq!(locks.len(), 0, "the last holder removes the entry");
    }

    #[test]
    fn repo_lock_never_removes_a_replacement_entry() {
        let locks = RepoLockMap::default();
        let first = locks.acquire("repo");
        let replacement = Arc::new(Semaphore::new(1));
        locks
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert("repo".to_string(), replacement.clone());
        drop(first);
        let current = locks
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get("repo")
            .cloned()
            .expect("replacement entry");
        assert!(
            Arc::ptr_eq(&current, &replacement),
            "dropping a stale guard must not remove the replacement"
        );
    }

    #[test]
    fn repository_status_path_prefers_explicit_repo_path() {
        let request = OperationRequest {
            repo_path: Some("/tmp/explicit-repo".to_string()),
            directory: Some("/tmp/directory-repo".to_string()),
            ..Default::default()
        };
        assert_eq!(
            request.repo_path_for_status(),
            PathBuf::from("/tmp/explicit-repo")
        );
    }

    #[test]
    fn repository_status_path_uses_directory_before_current_dir() {
        let request = OperationRequest {
            directory: Some("/tmp/directory-repo".to_string()),
            ..Default::default()
        };
        assert_eq!(
            request.repo_path_for_status(),
            PathBuf::from("/tmp/directory-repo")
        );
    }

    #[test]
    fn repository_status_path_defaults_to_current_dir() {
        let request = OperationRequest::default();
        let expected = std::env::current_dir().expect("current directory");
        assert_eq!(request.repo_path_for_status(), expected);
    }

    #[test]
    fn repository_status_path_ignores_blank_explicit_path() {
        let request = OperationRequest {
            repo_path: Some("  ".to_string()),
            directory: Some("/tmp/directory-repo".to_string()),
            ..Default::default()
        };
        assert_eq!(
            request.repo_path_for_status(),
            PathBuf::from("/tmp/directory-repo")
        );
    }
}
