//! `ZoteroServer` — 6-tool MCP surface backed by `hkask-zotero`.

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use hkask_mcp_server::server::{McpToolError, execute_tool};
use hkask_zotero::{
    CitationFormat, CorpusBinding, EndpointMode, LibraryTarget, PublishManifestRequest,
    PublishMode, SearchQuery, SubscriptionStore, ZoteroClient, ZoteroConfig, ZoteroError,
    ZoteroSubscription, build_zk_ref_open_manifest, validate_subscription_id,
};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

hkask_mcp_server::mcp_server!(
    pub struct ZoteroServer {
        pub client: Arc<ZoteroClient>,
        pub subscriptions: Arc<SubscriptionStore>,
        pub artifacts_dir: PathBuf,
    } = crate::ontology::annotate;
);

fn map_zotero_error(error: ZoteroError) -> McpToolError {
    match error {
        ZoteroError::Unauthorized(msg) => McpToolError::permission_denied(msg),
        ZoteroError::Forbidden { message, .. } => McpToolError::permission_denied(message),
        ZoteroError::NotFound(msg) => McpToolError::not_found(msg),
        ZoteroError::InvalidConfig(_) | ZoteroError::LicenseGateRejected { .. } => {
            McpToolError::invalid_argument(error.to_string())
        }
        ZoteroError::VersionConflict { .. }
        | ZoteroError::ServerIdMismatch
        | ZoteroError::GroupCreationUnsupported => {
            McpToolError::failed_precondition(error.to_string())
        }
        ZoteroError::RateLimited { .. } => McpToolError::rate_limited(error.to_string()),
        ZoteroError::Transport(_) => McpToolError::unavailable(error.to_string()),
        ZoteroError::Io(_) => McpToolError::internal(error.to_string()),
    }
}

/// Canonicalize `path` by resolving its deepest existing ancestor and appending
/// any trailing non-existent components. Rejects any `..` component up front.
fn resolve_containment_path(raw: &Path, label: &str) -> Result<PathBuf, McpToolError> {
    if raw.as_os_str().is_empty() {
        return Err(McpToolError::invalid_argument(format!(
            "{label} must not be empty"
        )));
    }
    if raw.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(McpToolError::invalid_argument(format!(
            "{label} must not contain '..' path traversal components: '{}'",
            raw.display()
        )));
    }
    let abs = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| McpToolError::internal(format!("resolve current_dir: {e}")))?
            .join(raw)
    };
    let mut existing = abs.as_path();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        match existing.file_name() {
            Some(name) => {
                suffix.push(name.to_os_string());
                match existing.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => existing = parent,
                    _ => break,
                }
            }
            None => break,
        }
    }
    let mut base = if existing.exists() {
        std::fs::canonicalize(existing).map_err(|e| {
            McpToolError::permission_denied(format!(
                "cannot canonicalize {label} '{}': {e}",
                raw.display()
            ))
        })?
    } else {
        existing.to_path_buf()
    };
    for part in suffix.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

fn find_repo_root() -> Option<PathBuf> {
    let mut dir = std::env::current_dir().ok()?;
    loop {
        if dir.join(".git").exists()
            || (dir.join("Cargo.toml").exists() && dir.join("kask").is_dir())
        {
            return Some(dir);
        }
        if !dir.pop() {
            return None;
        }
    }
}

fn validate_path_contained_under(
    candidate: &str,
    allowed_roots: &[PathBuf],
    label: &str,
) -> Result<PathBuf, McpToolError> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return Err(McpToolError::invalid_argument(format!(
            "{label} must not be blank"
        )));
    }
    let resolved = resolve_containment_path(Path::new(trimmed), label)?;
    for root in allowed_roots {
        if let Ok(canon_root) = resolve_containment_path(root, "allowed_root") {
            if resolved.starts_with(&canon_root) {
                return Ok(resolved);
            }
        }
    }
    Err(McpToolError::permission_denied(format!(
        "{label} '{}' is outside the allowed directory roots",
        trimmed
    )))
}

fn resolve_target(
    config: &ZoteroConfig,
    user_id: Option<&str>,
    group_id: Option<&str>,
) -> Result<LibraryTarget, McpToolError> {
    match (user_id, group_id) {
        (Some(_), Some(_)) => Err(McpToolError::invalid_argument(
            "supply either user_id or group_id, not both",
        )),
        (Some(uid), None) => Ok(LibraryTarget::User {
            user_id: uid.trim().to_string(),
        }),
        (None, Some(gid)) => Ok(LibraryTarget::Group {
            group_id: gid.trim().to_string(),
        }),
        (None, None) => {
            if let Some(uid) = &config.user_id {
                Ok(LibraryTarget::User {
                    user_id: uid.clone(),
                })
            } else if let Some(gid) = &config.default_group_id {
                Ok(LibraryTarget::Group {
                    group_id: gid.clone(),
                })
            } else {
                Err(McpToolError::invalid_argument(
                    "library target required: supply user_id or group_id (or configure HKASK_ZOTERO_USER_ID / HKASK_ZOTERO_DEFAULT_GROUP_ID)",
                ))
            }
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroSearchRequest {
    /// Numeric Zotero user ID (mutually exclusive with group_id).
    pub user_id: Option<String>,
    /// Numeric Zotero group ID (mutually exclusive with user_id).
    pub group_id: Option<String>,
    /// Free-text query string.
    pub q: Option<String>,
    /// Query mode: "titleCreatorYear" or "everything".
    pub qmode: Option<String>,
    /// Filter by tag.
    pub tag: Option<String>,
    /// Filter by Zotero itemType (such as journalArticle, book, report).
    pub item_type: Option<String>,
    /// Restrict search to a specific collection key.
    pub collection_key: Option<String>,
    /// Maximum items returned (1..=100, default 25).
    pub limit: Option<u32>,
    /// Pagination start offset.
    pub start: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroGetItemRequest {
    /// Numeric Zotero user ID (mutually exclusive with group_id).
    pub user_id: Option<String>,
    /// Numeric Zotero group ID (mutually exclusive with user_id).
    pub group_id: Option<String>,
    /// Zotero 8-character item key.
    pub item_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroExportCitationsRequest {
    /// Numeric Zotero user ID (mutually exclusive with group_id).
    pub user_id: Option<String>,
    /// Numeric Zotero group ID (mutually exclusive with user_id).
    pub group_id: Option<String>,
    /// One to 50 Zotero item keys to export.
    pub item_keys: Vec<String>,
    /// Export format: csljson, bibtex, biblatex, rdf_bibliontology, rdf_dc, or bib.
    pub format: CitationFormat,
}

/// Closed action set for `zotero_subscription_manage` (parse-don't-validate).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionAction {
    List,
    Upsert,
    Remove,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroSubscriptionManageRequest {
    /// Action: "list", "upsert", or "remove".
    pub action: SubscriptionAction,
    /// Subscription identifier (required for upsert and remove).
    pub subscription_id: Option<String>,
    /// Numeric Zotero user ID (for upsert; mutually exclusive with group_id).
    pub user_id: Option<String>,
    /// Numeric Zotero group ID (for upsert; mutually exclusive with user_id).
    pub group_id: Option<String>,
    /// Optional collection key within the library.
    pub collection_key: Option<String>,
    /// Corpus entity_ref_prefix (for upsert).
    pub entity_ref_prefix: Option<String>,
    /// Bound SQLCipher database path (for upsert).
    pub db_path: Option<String>,
    /// Staging directory for delta manifests (for upsert).
    pub staging_dir: Option<String>,
    /// License policy label (default "d10_allowlist").
    pub license_policy: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroSyncDeltaRequest {
    /// Registered subscription identifier from zotero_subscription_manage.
    pub subscription_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ZoteroPublishManifestRequest {
    /// Numeric Zotero user ID (mutually exclusive with group_id).
    pub user_id: Option<String>,
    /// Numeric Zotero group ID (mutually exclusive with user_id).
    pub group_id: Option<String>,
    /// Target collection key (supply collection_key or collection_name).
    pub collection_key: Option<String>,
    /// Target collection name to resolve (defaults to "zk-ref-open" when collection_key is omitted).
    pub collection_name: Option<String>,
    /// Path to the committed bundle.json (defaults to kask/registry/zk-ref-open/bundle.json under repo root or HKASK_ARTIFACTS_DIR).
    pub bundle_json_path: String,
    /// Preview diff without writing to Zotero (defaults to true; pass false only after operator approval).
    pub dry_run: Option<bool>,
}

#[tool_router(router = zotero_router, vis = "pub(crate)")]
impl ZoteroServer {
    #[tool(
        description = "Search items in a Zotero personal or group library by query, tag, item type, or collection."
    )]
    pub async fn zotero_search(
        &self,
        Parameters(req): Parameters<ZoteroSearchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_search", async {
            let target = resolve_target(
                self.client.config(),
                req.user_id.as_deref(),
                req.group_id.as_deref(),
            )?;
            let query = SearchQuery {
                q: req.q,
                qmode: req.qmode,
                tag: req.tag,
                item_type: req.item_type,
                collection_key: req.collection_key,
                limit: req.limit,
                start: req.start,
            };
            let result = self
                .client
                .search_items(&target, &query)
                .await
                .map_err(map_zotero_error)?;
            serde_json::to_value(result).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Fetch a single Zotero item along with its child notes, PDF highlights, annotations, and attachment records."
    )]
    pub async fn zotero_get_item(
        &self,
        Parameters(req): Parameters<ZoteroGetItemRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_get_item", async {
            let target = resolve_target(
                self.client.config(),
                req.user_id.as_deref(),
                req.group_id.as_deref(),
            )?;
            let result = self
                .client
                .get_item_with_annotations(&target, &req.item_key)
                .await
                .map_err(map_zotero_error)?;
            serde_json::to_value(result).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Export citations for up to 50 Zotero item keys in CSL-JSON, BibTeX, BibLaTeX, RDF BIBO, RDF DC, or formatted CSL."
    )]
    pub async fn zotero_export_citations(
        &self,
        Parameters(req): Parameters<ZoteroExportCitationsRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_export_citations", async {
            let target = resolve_target(
                self.client.config(),
                req.user_id.as_deref(),
                req.group_id.as_deref(),
            )?;
            let exported = self
                .client
                .export_citations(&target, &req.item_keys, req.format)
                .await
                .map_err(map_zotero_error)?;
            Ok(json!({
                "format": req.format.as_api_param(),
                "item_count": req.item_keys.len(),
                "content": exported,
            }))
        })
        .await
    }

    #[tool(
        description = "List, upsert, or remove persisted Zotero-to-corpus subscription bindings with partitioned sync cursors."
    )]
    pub async fn zotero_subscription_manage(
        &self,
        Parameters(req): Parameters<ZoteroSubscriptionManageRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_subscription_manage", async {
            match req.action {
                SubscriptionAction::List => {
                    let subs = self.subscriptions.list().map_err(map_zotero_error)?;
                    Ok(json!({
                        "store_path": self.subscriptions.path().display().to_string(),
                        "count": subs.len(),
                        "subscriptions": subs,
                    }))
                }
                SubscriptionAction::Upsert => {
                    let subscription_id = req.subscription_id.ok_or_else(|| {
                        McpToolError::invalid_argument("subscription_id required for upsert")
                    })?;
                    validate_subscription_id(&subscription_id).map_err(map_zotero_error)?;
                    let target = resolve_target(
                        self.client.config(),
                        req.user_id.as_deref(),
                        req.group_id.as_deref(),
                    )?;
                    let entity_ref_prefix = req.entity_ref_prefix.ok_or_else(|| {
                        McpToolError::invalid_argument("entity_ref_prefix required for upsert")
                    })?;
                    let db_path = req.db_path.ok_or_else(|| {
                        McpToolError::invalid_argument("db_path required for upsert")
                    })?;
                    let staging_dir = match req.staging_dir {
                        Some(raw) => validate_path_contained_under(
                            &raw,
                            std::slice::from_ref(&self.artifacts_dir),
                            "staging_dir",
                        )?
                        .display()
                        .to_string(),
                        None => self
                            .artifacts_dir
                            .join("zotero-mcp")
                            .join("staging")
                            .join(&subscription_id)
                            .display()
                            .to_string(),
                    };
                    let (existing_cursors, existing_last_synced_at) =
                        match self.subscriptions.get(&subscription_id) {
                            Ok(existing) => (existing.cursors, existing.last_synced_at),
                            Err(ZoteroError::NotFound(_)) => (Default::default(), None),
                            Err(err) => return Err(map_zotero_error(err)),
                        };
                    let sub = ZoteroSubscription {
                        subscription_id,
                        target,
                        collection_key: req.collection_key,
                        corpus_binding: CorpusBinding {
                            entity_ref_prefix,
                            db_path,
                            staging_dir,
                        },
                        license_policy: req
                            .license_policy
                            .unwrap_or_else(|| "d10_allowlist".to_string()),
                        cursors: existing_cursors,
                        last_synced_at: existing_last_synced_at,
                    };
                    let saved = self.subscriptions.upsert(sub).map_err(map_zotero_error)?;
                    serde_json::to_value(saved).map_err(|e| McpToolError::internal(e.to_string()))
                }
                SubscriptionAction::Remove => {
                    let subscription_id = req.subscription_id.ok_or_else(|| {
                        McpToolError::invalid_argument("subscription_id required for remove")
                    })?;
                    validate_subscription_id(&subscription_id).map_err(map_zotero_error)?;
                    let removed = self
                        .subscriptions
                        .remove(&subscription_id)
                        .map_err(map_zotero_error)?;
                    Ok(json!({
                        "subscription_id": subscription_id,
                        "removed": removed,
                    }))
                }
            }
        })
        .await
    }

    #[tool(
        description = "Synchronize incremental Zotero collection changes since the partitioned cursor into a corpus staging manifest."
    )]
    pub async fn zotero_sync_delta(
        &self,
        Parameters(req): Parameters<ZoteroSyncDeltaRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_sync_delta", async {
            validate_subscription_id(&req.subscription_id).map_err(map_zotero_error)?;
            let sub = self
                .subscriptions
                .get(&req.subscription_id)
                .map_err(map_zotero_error)?;
            let staging_root = validate_path_contained_under(
                &sub.corpus_binding.staging_dir,
                std::slice::from_ref(&self.artifacts_dir),
                "staging_dir",
            )?;
            let result = self
                .client
                .sync_collection_delta(&sub, &staging_root)
                .await
                .map_err(map_zotero_error)?;
            if let Some(new_ver) = result.new_version {
                let now = chrono::Utc::now().to_rfc3339();
                self.subscriptions
                    .update_cursor(&sub.subscription_id, &result.cursor_partition, new_ver, now)
                    .map_err(map_zotero_error)?;
            }
            serde_json::to_value(result).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Publish the D10-validated zk-ref-open bibliographic manifest into a Zotero collection with dry-run preview by default."
    )]
    pub async fn zotero_publish_manifest(
        &self,
        Parameters(req): Parameters<ZoteroPublishManifestRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "zotero_publish_manifest", async {
            let target = resolve_target(
                self.client.config(),
                req.user_id.as_deref(),
                req.group_id.as_deref(),
            )?;
            let mut allowed_bundle_roots = vec![self.artifacts_dir.clone()];
            if let Some(repo_root) = find_repo_root() {
                allowed_bundle_roots.push(repo_root);
            }
            let bundle_path = validate_path_contained_under(
                &req.bundle_json_path,
                &allowed_bundle_roots,
                "bundle_json_path",
            )?;
            let summary = build_zk_ref_open_manifest(
                &self.artifacts_dir,
                &bundle_path,
                req.collection_key.as_deref(),
            )
            .map_err(map_zotero_error)?;

            let publish_req = PublishManifestRequest {
                collection_key: req.collection_key,
                collection_name: req
                    .collection_name
                    .or_else(|| Some("zk-ref-open".to_string())),
                mode: PublishMode::MetadataAndLinksOnly,
                dry_run: req.dry_run.unwrap_or(true),
                items: summary.items,
            };
            let report = self
                .client
                .publish_manifest_batch(&target, &publish_req)
                .await
                .map_err(map_zotero_error)?;
            Ok(json!({
                "run_id": summary.run_id,
                "census_path": summary.census_path,
                "with_url": summary.with_url,
                "by_item_type": summary.by_item_type,
                "report": report,
            }))
        })
        .await
    }
}

#[tool_handler(router = Self::zotero_router())]
impl rmcp::ServerHandler for ZoteroServer {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "hkask-mcp-zotero",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(
            "Zotero Data Service MCP server: search libraries, read item annotations, export citations, run partitioned ?since= delta syncs, and publish D10-validated zk-ref-open manifests (dry_run defaults to true).",
        )
    }
}

fn credential_requirements() -> Vec<hkask_mcp_server::CredentialRequirement> {
    vec![hkask_mcp_server::CredentialRequirement::optional(
        "HKASK_ZOTERO_API_KEY",
        "Scoped Zotero Web API v3 key from Settings > Kask > Data Services (required for private libraries and writes; optional for public groups and local Zotero Desktop)",
    )]
}

fn resolve_artifacts_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("HKASK_ARTIFACTS_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Documents").join("zk-data");
    }
    PathBuf::from("zk-data")
}

pub async fn run() -> Result<(), hkask_mcp_server::McpError> {
    hkask_mcp_server::run_server(
        "hkask-mcp-zotero",
        env!("CARGO_PKG_VERSION"),
        |ctx: hkask_mcp_server::ServerContext| {
            let api_key = ctx
                .credentials
                .get("HKASK_ZOTERO_API_KEY")
                .map(|s| s.to_string());
            let endpoint_mode = std::env::var("HKASK_ZOTERO_ENDPOINT_MODE")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|s| EndpointMode::parse(&s))
                .transpose()
                .map_err(|e| {
                    hkask_mcp_server::McpError::Infrastructure(
                        hkask_types::InfrastructureError::Io(e.to_string()),
                    )
                })?
                .unwrap_or(EndpointMode::LocalFirst);

            let mut config = ZoteroConfig {
                endpoint_mode,
                user_id: std::env::var("HKASK_ZOTERO_USER_ID")
                    .ok()
                    .filter(|s| !s.trim().is_empty()),
                default_group_id: std::env::var("HKASK_ZOTERO_DEFAULT_GROUP_ID")
                    .ok()
                    .filter(|s| !s.trim().is_empty()),
                api_key,
                ..ZoteroConfig::default()
            };
            if let Ok(local_url) = std::env::var("HKASK_ZOTERO_LOCAL_API_URL") {
                if !local_url.trim().is_empty() {
                    config.local_api_url = local_url;
                }
            }
            let client = Arc::new(ZoteroClient::new(config).map_err(|e| {
                hkask_mcp_server::McpError::Infrastructure(hkask_types::InfrastructureError::Io(
                    format!("zotero client init: {e}"),
                ))
            })?);
            let artifacts_dir = resolve_artifacts_dir();
            // Machine state belongs in the data dir; the artifacts dir is for
            // user-visible outputs (D28). Subscription bindings are internal.
            let subscriptions = Arc::new(SubscriptionStore::under_data_dir(
                &hkask_types::agent_paths::resolve_data_dir(),
            ));
            Ok(ZoteroServer::new(
                ctx.webid,
                client,
                subscriptions,
                artifacts_dir,
            ))
        },
        credential_requirements(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_types::McpErrorKind;

    #[test]
    fn map_zotero_error_classifies_rate_limited_and_transport() {
        let rl = map_zotero_error(ZoteroError::RateLimited {
            retry_after_secs: 10,
        });
        assert_eq!(rl.kind, McpErrorKind::RateLimited);

        let tr = map_zotero_error(ZoteroError::Transport("connection refused".into()));
        assert_eq!(tr.kind, McpErrorKind::Unavailable);

        let io = map_zotero_error(ZoteroError::Io("disk full".into()));
        assert_eq!(io.kind, McpErrorKind::Internal);
    }
}
