//! Core types, validated configuration, and unified error enum for `hkask-zotero`.

use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_WEB_API_URL: &str = "https://api.zotero.org";
pub const DEFAULT_LOCAL_API_URL: &str = "http://localhost:23119/api";
pub const MAX_WEB_CONCURRENCY: usize = 4;
pub const ZOTERO_WRITE_BATCH_LIMIT: usize = 50;
pub const MAX_SYNC_PAGES: usize = 100;

/// Validate a Zotero item or collection key before URL path interpolation.
///
/// Keys must be 1..=32 ASCII alphanumeric characters (`[A-Za-z0-9]`).
pub fn validate_zotero_key<'a>(key: &'a str, field: &str) -> Result<&'a str, ZoteroError> {
    let trimmed = key.trim();
    if trimmed.is_empty()
        || trimmed.len() > 32
        || !trimmed.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(ZoteroError::InvalidConfig(format!(
            "{field} must be 1..=32 ASCII alphanumeric characters, got '{trimmed}'"
        )));
    }
    Ok(trimmed)
}

fn is_exact_loopback_host(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => domain.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// Unified error type for `hkask-zotero` — dependency transport/parse errors
/// are mapped into module-level variants, never leaked raw.
#[derive(Debug, Error)]
pub enum ZoteroError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden (local_api_disabled={local_api_disabled}): {message}")]
    Forbidden {
        local_api_disabled: bool,
        message: String,
    },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("version conflict (current_version={current_version:?}): {message}")]
    VersionConflict {
        current_version: Option<u64>,
        message: String,
    },
    #[error("Zotero-Server-ID mismatch; local version cursor must be reset")]
    ServerIdMismatch,
    #[error("rate limited by Zotero API; retry after {retry_after_secs}s")]
    RateLimited { retry_after_secs: u64 },
    #[error("D10 license gate rejected upload: {violations:?}")]
    LicenseGateRejected { violations: Vec<String> },
    #[error(
        "Zotero Web API v3 has no POST /groups endpoint; create groups on zotero.org/groups/new"
    )]
    GroupCreationUnsupported,
    #[error("invalid Zotero configuration or input: {0}")]
    InvalidConfig(String),
    #[error("I/O error: {0}")]
    Io(String),
    #[error("HTTP transport error: {0}")]
    Transport(String),
}

/// Endpoint selection strategy for Local API v3 vs. Web API v3.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointMode {
    #[default]
    LocalFirst,
    WebOnly,
    LocalOnly,
}

impl EndpointMode {
    pub fn parse(raw: &str) -> Result<Self, ZoteroError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "local_first" => Ok(Self::LocalFirst),
            "web_only" => Ok(Self::WebOnly),
            "local_only" => Ok(Self::LocalOnly),
            other => Err(ZoteroError::InvalidConfig(format!(
                "unknown endpoint_mode '{other}'; expected one of: local_first, web_only, local_only"
            ))),
        }
    }
}

/// Target Zotero library — supports both personal libraries (`/users/<id>`)
/// and shared group libraries (`/groups/<id>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LibraryTarget {
    User { user_id: String },
    Group { group_id: String },
}

impl LibraryTarget {
    pub fn validate(&self) -> Result<(), ZoteroError> {
        let id = match self {
            Self::User { user_id } => user_id,
            Self::Group { group_id } => group_id,
        };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(ZoteroError::InvalidConfig(format!(
                "Zotero library ID must be a non-empty numeric string, got '{id}'"
            )));
        }
        Ok(())
    }

    /// URL path prefix for Zotero API v3 (`/users/<id>` or `/groups/<id>`).
    pub fn api_prefix(&self) -> String {
        match self {
            Self::User { user_id } => format!("/users/{user_id}"),
            Self::Group { group_id } => format!("/groups/{group_id}"),
        }
    }
}

/// Validated configuration for [`crate::ZoteroClient`].
#[derive(Clone, Serialize, Deserialize)]
pub struct ZoteroConfig {
    pub endpoint_mode: EndpointMode,
    pub user_id: Option<String>,
    pub default_group_id: Option<String>,
    #[serde(skip_serializing)]
    pub api_key: Option<String>,
    pub local_api_url: String,
    pub web_api_url: String,
    pub max_concurrency: usize,
    pub timeout_secs: u64,
}

impl fmt::Debug for ZoteroConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZoteroConfig")
            .field("endpoint_mode", &self.endpoint_mode)
            .field("user_id", &self.user_id)
            .field("default_group_id", &self.default_group_id)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("local_api_url", &self.local_api_url)
            .field("web_api_url", &self.web_api_url)
            .field("max_concurrency", &self.max_concurrency)
            .field("timeout_secs", &self.timeout_secs)
            .finish()
    }
}

impl Default for ZoteroConfig {
    fn default() -> Self {
        Self {
            endpoint_mode: EndpointMode::LocalFirst,
            user_id: None,
            default_group_id: None,
            api_key: None,
            local_api_url: DEFAULT_LOCAL_API_URL.to_string(),
            web_api_url: DEFAULT_WEB_API_URL.to_string(),
            max_concurrency: MAX_WEB_CONCURRENCY,
            timeout_secs: 30,
        }
    }
}

impl ZoteroConfig {
    pub fn validate(&self) -> Result<(), ZoteroError> {
        if self.max_concurrency == 0 || self.max_concurrency > MAX_WEB_CONCURRENCY {
            return Err(ZoteroError::InvalidConfig(format!(
                "max_concurrency must be in 1..={MAX_WEB_CONCURRENCY}, got {}",
                self.max_concurrency
            )));
        }
        if self.timeout_secs == 0 || self.timeout_secs > 300 {
            return Err(ZoteroError::InvalidConfig(format!(
                "timeout_secs must be in 1..=300, got {}",
                self.timeout_secs
            )));
        }
        if let Some(uid) = &self.user_id {
            if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) {
                return Err(ZoteroError::InvalidConfig(format!(
                    "user_id must be numeric, got '{uid}'"
                )));
            }
        }
        if let Some(gid) = &self.default_group_id {
            if gid.is_empty() || !gid.chars().all(|c| c.is_ascii_digit()) {
                return Err(ZoteroError::InvalidConfig(format!(
                    "default_group_id must be numeric, got '{gid}'"
                )));
            }
        }
        let web_url = url::Url::parse(&self.web_api_url)
            .map_err(|e| ZoteroError::InvalidConfig(format!("invalid web_api_url: {e}")))?;
        if !web_url.username().is_empty() || web_url.password().is_some() {
            return Err(ZoteroError::InvalidConfig(
                "web_api_url must not contain embedded credentials".to_string(),
            ));
        }
        let web_allowed = (web_url.scheme() == "https" && web_url.host().is_some())
            || (web_url.scheme() == "http" && is_exact_loopback_host(&web_url));
        if !web_allowed {
            return Err(ZoteroError::InvalidConfig(
                "web_api_url must use https:// or http:// with an exact loopback host (127.0.0.1, localhost, ::1)"
                    .to_string(),
            ));
        }

        let local_url = url::Url::parse(&self.local_api_url)
            .map_err(|e| ZoteroError::InvalidConfig(format!("invalid local_api_url: {e}")))?;
        if !local_url.username().is_empty() || local_url.password().is_some() {
            return Err(ZoteroError::InvalidConfig(
                "local_api_url must not contain embedded credentials".to_string(),
            ));
        }
        let local_allowed =
            matches!(local_url.scheme(), "http" | "https") && is_exact_loopback_host(&local_url);
        if !local_allowed {
            return Err(ZoteroError::InvalidConfig(
                "local_api_url must use http:// or https:// with an exact loopback host (127.0.0.1, localhost, ::1)"
                    .to_string(),
            ));
        }
        Ok(())
    }
}

/// Supported citation export formats on Zotero API v3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CitationFormat {
    Csljson,
    Bibtex,
    Biblatex,
    RdfBibliontology,
    RdfDc,
    Bib,
}

impl CitationFormat {
    pub fn as_api_param(self) -> &'static str {
        match self {
            Self::Csljson => "csljson",
            Self::Bibtex => "bibtex",
            Self::Biblatex => "biblatex",
            Self::RdfBibliontology => "rdf_bibliontology",
            Self::RdfDc => "rdf_dc",
            Self::Bib => "bib",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ZoteroError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "csljson" => Ok(Self::Csljson),
            "bibtex" => Ok(Self::Bibtex),
            "biblatex" => Ok(Self::Biblatex),
            "rdf_bibliontology" => Ok(Self::RdfBibliontology),
            "rdf_dc" => Ok(Self::RdfDc),
            "bib" => Ok(Self::Bib),
            other => Err(ZoteroError::InvalidConfig(format!(
                "unsupported citation format '{other}'; expected one of: csljson, bibtex, biblatex, rdf_bibliontology, rdf_dc, bib"
            ))),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
    pub qmode: Option<String>,
    pub tag: Option<String>,
    pub item_type: Option<String>,
    pub collection_key: Option<String>,
    pub limit: Option<u32>,
    pub start: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoteroItemSummary {
    pub key: String,
    pub version: u64,
    pub item_type: String,
    pub title: String,
    pub creators: Vec<String>,
    pub date: String,
    pub url: String,
    pub doi: String,
    pub tags: Vec<String>,
    pub collections: Vec<String>,
    pub extra: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZoteroCollectionSummary {
    pub key: String,
    pub version: u64,
    pub name: String,
    pub parent_collection: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResponse {
    pub endpoint: String,
    pub library_version: Option<u64>,
    pub total_results: Option<u64>,
    pub items: Vec<ZoteroItemSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemWithAnnotations {
    pub endpoint: String,
    pub item: ZoteroItemSummary,
    pub notes: Vec<serde_json::Value>,
    pub annotations: Vec<serde_json::Value>,
    pub attachments: Vec<serde_json::Value>,
}

/// D10 publish mode — defaults to `MetadataAndLinksOnly` (zero file uploads).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishMode {
    #[default]
    MetadataAndLinksOnly,
}

/// One Zotero item ready to upsert into a target library/collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishItemPayload {
    /// Canonical source filename (`zk-ref-open-source` join key).
    pub source_key: String,
    /// Raw source SHA-256 (`zk-ref-open-sha256`).
    pub sha256: String,
    /// D10 license class (e.g. `operator_owned`, `cc_open`).
    pub license: String,
    /// Zotero Web API v3 item object (written to `POST /items` or `PATCH /items/<key>`).
    pub zotero_data: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishManifestRequest {
    /// Target collection key (if known) or collection name to resolve.
    pub collection_key: Option<String>,
    pub collection_name: Option<String>,
    pub mode: PublishMode,
    pub dry_run: bool,
    pub items: Vec<PublishItemPayload>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishReport {
    pub dry_run: bool,
    pub endpoint: String,
    pub collection_key: String,
    pub desired_count: usize,
    pub existing_count: usize,
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub contracted: usize,
    pub batches_sent: usize,
    pub sample_adds: Vec<String>,
    pub sample_updates: Vec<String>,
    pub sample_contracts: Vec<String>,
}

/// Multi-corpus subscription binding (`{data_dir}/mcp/zotero/subscriptions.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorpusBinding {
    pub entity_ref_prefix: String,
    pub db_path: String,
    pub staging_dir: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoteroSubscription {
    pub subscription_id: String,
    pub target: LibraryTarget,
    pub collection_key: Option<String>,
    pub corpus_binding: CorpusBinding,
    pub license_policy: String,
    /// Partitioned version cursors: `"web"` or `"local:<Zotero-Server-ID>"`.
    #[serde(default)]
    pub cursors: BTreeMap<String, u64>,
    pub last_synced_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeltaSyncResult {
    pub subscription_id: String,
    pub endpoint: String,
    pub cursor_partition: String,
    pub prior_version: Option<u64>,
    pub new_version: Option<u64>,
    pub not_modified: bool,
    pub delta_item_count: usize,
    pub manifest_path: String,
}
