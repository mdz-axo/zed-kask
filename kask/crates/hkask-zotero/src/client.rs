//! Concrete Zotero Local API v3 + Web API v3 HTTP client (5 public operations).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::manifest::extract_extra_field;
use crate::types::{
    CitationFormat, DeltaSyncResult, EndpointMode, ItemWithAnnotations, LibraryTarget,
    PublishManifestRequest, PublishReport, SearchQuery, SearchResponse, ZOTERO_WRITE_BATCH_LIMIT,
    ZoteroCollectionSummary, ZoteroConfig, ZoteroError, ZoteroItemSummary, ZoteroSubscription,
};

const MAX_ZOTERO_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ZOTERO_ERROR_BODY_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ZoteroClient {
    config: ZoteroConfig,
    http: Client,
}

impl ZoteroClient {
    pub fn new(config: ZoteroConfig) -> Result<Self, ZoteroError> {
        config.validate()?;
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(config.timeout_secs.min(10)))
            .timeout(Duration::from_secs(config.timeout_secs))
            .build()
            .map_err(|e| ZoteroError::Transport(format!("build HTTP client: {e}")))?;
        Ok(Self { config, http })
    }

    pub fn config(&self) -> &ZoteroConfig {
        &self.config
    }

    /// 1. Search items in a Zotero user or group library (optionally scoped to a collection).
    pub async fn search_items(
        &self,
        target: &LibraryTarget,
        query: &SearchQuery,
    ) -> Result<SearchResponse, ZoteroError> {
        target.validate()?;
        let mut params: Vec<(&str, String)> = vec![("format", "json".to_string())];
        if let Some(q) = &query.q {
            if !q.trim().is_empty() {
                params.push(("q", q.clone()));
            }
        }
        if let Some(qmode) = &query.qmode {
            params.push(("qmode", qmode.clone()));
        }
        if let Some(tag) = &query.tag {
            params.push(("tag", tag.clone()));
        }
        if let Some(it) = &query.item_type {
            params.push(("itemType", it.clone()));
        }
        let limit = query.limit.unwrap_or(25).clamp(1, 100);
        params.push(("limit", limit.to_string()));
        if let Some(start) = query.start {
            params.push(("start", start.to_string()));
        }

        let path = match &query.collection_key {
            Some(col) if !col.trim().is_empty() => {
                format!(
                    "{}/collections/{}/items/top",
                    target.api_prefix(),
                    col.trim()
                )
            }
            _ => format!("{}/items/top", target.api_prefix()),
        };

        let (endpoint, resp) = self.get_with_endpoint(&path, &params, None).await?;
        let library_version = parse_u64_header(resp.headers(), "last-modified-version");
        let total_results = parse_u64_header(resp.headers(), "total-results");
        let raw_items: Vec<Value> =
            read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, "decode search response").await?;

        let items = raw_items.iter().map(parse_item_summary).collect();
        Ok(SearchResponse {
            endpoint,
            library_version,
            total_results,
            items,
        })
    }

    /// 2. Fetch one item plus its child notes, PDF highlights/annotations, and attachments.
    pub async fn get_item_with_annotations(
        &self,
        target: &LibraryTarget,
        item_key: &str,
    ) -> Result<ItemWithAnnotations, ZoteroError> {
        target.validate()?;
        let key = item_key.trim();
        if key.is_empty() {
            return Err(ZoteroError::InvalidConfig(
                "item_key must not be blank".to_string(),
            ));
        }

        let item_path = format!("{}/items/{key}", target.api_prefix());
        let (endpoint, item_resp) = self
            .get_with_endpoint(&item_path, &[("format", "json".to_string())], None)
            .await?;
        let raw_item: Value =
            read_bounded_json(item_resp, MAX_ZOTERO_RESPONSE_BYTES, "decode item").await?;

        let children_path = format!("{}/items/{key}/children", target.api_prefix());
        let (_, children_resp) = self
            .get_with_endpoint(&children_path, &[("format", "json".to_string())], None)
            .await?;
        let raw_children: Vec<Value> =
            read_bounded_json(children_resp, MAX_ZOTERO_RESPONSE_BYTES, "decode children").await?;

        let mut notes = Vec::new();
        let mut annotations = Vec::new();
        let mut attachments = Vec::new();
        for child in raw_children {
            let kind = child
                .pointer("/data/itemType")
                .and_then(Value::as_str)
                .unwrap_or("");
            match kind {
                "note" => notes.push(child),
                "annotation" => annotations.push(child),
                "attachment" => attachments.push(child),
                _ => {}
            }
        }

        Ok(ItemWithAnnotations {
            endpoint,
            item: parse_item_summary(&raw_item),
            notes,
            annotations,
            attachments,
        })
    }

    /// 3. Fetch incremental `?since=` changes for a bound subscription and write
    /// a deterministic delta manifest into `staging_root` (never mutates a sealed DB).
    pub async fn sync_collection_delta(
        &self,
        sub: &ZoteroSubscription,
        staging_root: &Path,
    ) -> Result<DeltaSyncResult, ZoteroError> {
        sub.target.validate()?;
        let path = match &sub.collection_key {
            Some(col) if !col.trim().is_empty() => {
                format!(
                    "{}/collections/{}/items/top",
                    sub.target.api_prefix(),
                    col.trim()
                )
            }
            _ => format!("{}/items/top", sub.target.api_prefix()),
        };

        // Determine active endpoint and partition-exact prior cursor so a local
        // Zotero-Server-ID cursor never collides with a Web API cursor.
        let (endpoint, is_local, cursor_partition) =
            self.resolve_sync_partition(&sub.target).await?;
        let prior_version = resolve_cursor_for_partition(&sub.cursors, &cursor_partition);

        fs::create_dir_all(staging_root)
            .map_err(|e| ZoteroError::Io(format!("create staging dir: {e}")))?;
        let manifest_path = staging_root.join(format!("delta-{}.json", sub.subscription_id));

        let mut all_summaries: Vec<ZoteroItemSummary> = Vec::new();
        let mut start = 0usize;
        let mut new_version: Option<u64> = None;

        loop {
            let mut params = vec![
                ("format", "json".to_string()),
                ("limit", "100".to_string()),
                ("start", start.to_string()),
            ];
            if let Some(v) = prior_version {
                params.push(("since", v.to_string()));
            }

            let resp = self
                .send_get(&endpoint, &path, &params, prior_version, is_local)
                .await?;

            if new_version.is_none() {
                new_version = parse_u64_header(resp.headers(), "last-modified-version");
            }

            if resp.status() == StatusCode::NOT_MODIFIED && start == 0 {
                return Ok(DeltaSyncResult {
                    subscription_id: sub.subscription_id.clone(),
                    endpoint,
                    cursor_partition,
                    prior_version,
                    new_version: new_version.or(prior_version),
                    not_modified: true,
                    delta_item_count: 0,
                    manifest_path: manifest_path.display().to_string(),
                });
            }

            let raw_items: Vec<Value> =
                read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, "decode delta items").await?;
            let batch_len = raw_items.len();
            all_summaries.extend(raw_items.iter().map(parse_item_summary));
            if batch_len < 100 {
                break;
            }
            start += batch_len;
        }

        let body = serde_json::to_string_pretty(&json!({
            "subscription_id": sub.subscription_id,
            "endpoint": endpoint,
            "cursor_partition": cursor_partition,
            "prior_version": prior_version,
            "new_version": new_version,
            "items": all_summaries,
        }))
        .map_err(|e| ZoteroError::InvalidConfig(format!("serialize delta manifest: {e}")))?;
        fs::write(&manifest_path, body)
            .map_err(|e| ZoteroError::Io(format!("write delta manifest: {e}")))?;

        Ok(DeltaSyncResult {
            subscription_id: sub.subscription_id.clone(),
            endpoint,
            cursor_partition,
            prior_version,
            new_version,
            not_modified: false,
            delta_item_count: all_summaries.len(),
            manifest_path: manifest_path.display().to_string(),
        })
    }

    /// 4. Export citations in CSL-JSON, BibTeX, BibLaTeX, RDF BIBO, RDF DC, or formatted CSL `bib`.
    pub async fn export_citations(
        &self,
        target: &LibraryTarget,
        item_keys: &[String],
        format: CitationFormat,
    ) -> Result<String, ZoteroError> {
        target.validate()?;
        if item_keys.is_empty() || item_keys.len() > ZOTERO_WRITE_BATCH_LIMIT {
            return Err(ZoteroError::InvalidConfig(format!(
                "item_keys must contain 1..={ZOTERO_WRITE_BATCH_LIMIT} keys, got {}",
                item_keys.len()
            )));
        }
        let path = format!("{}/items", target.api_prefix());
        let params = vec![
            ("itemKey", item_keys.join(",")),
            ("format", format.as_api_param().to_string()),
        ];
        let (_, resp) = self.get_with_endpoint(&path, &params, None).await?;
        read_bounded_text(resp, MAX_ZOTERO_RESPONSE_BYTES, "read citation export").await
    }

    /// 5. Idempotently upsert a manifest into an existing Zotero user/group collection
    /// (batches of 50, `Zotero-Write-Token`, `If-Unmodified-Since-Version`, non-destructive contractions).
    pub async fn publish_manifest_batch(
        &self,
        target: &LibraryTarget,
        req: &PublishManifestRequest,
    ) -> Result<PublishReport, ZoteroError> {
        target.validate()?;
        let api_key = self
            .config
            .api_key
            .as_deref()
            .filter(|k| !k.is_empty())
            .ok_or_else(|| {
                ZoteroError::Unauthorized(
                    "HKASK_ZOTERO_API_KEY is not configured; enter your scoped Zotero API key in Settings > Kask > Data Services".to_string(),
                )
            })?;

        let web_base = self.config.web_api_url.trim_end_matches('/');

        // Publish always writes to the Web API, so collection lookup and existing-item
        // version reads MUST use the exact same Web API endpoint (never local versions).
        let collection_key = match (&req.collection_key, &req.collection_name) {
            (Some(k), _) if !k.trim().is_empty() => k.trim().to_string(),
            (_, Some(name)) if !name.trim().is_empty() => {
                self.resolve_collection_key_web(web_base, target, name.trim())
                    .await?
            }
            _ => {
                return Err(ZoteroError::InvalidConfig(
                    "either collection_key or collection_name must be provided".to_string(),
                ));
            }
        };

        let existing_items = self
            .fetch_all_collection_items_web(web_base, target, &collection_key)
            .await?;

        let mut existing_by_source: HashMap<String, (ZoteroItemSummary, Value)> = HashMap::new();
        for (summary, raw) in &existing_items {
            if let Some(src) = extract_extra_field(&summary.extra, "zk-ref-open-source") {
                existing_by_source.insert(src.to_string(), (summary.clone(), raw.clone()));
            }
        }

        let mut to_add: Vec<(String, Value)> = Vec::new();
        let mut to_update: Vec<(String, String, u64, Value)> = Vec::new();
        let mut unchanged = 0usize;
        let mut desired_keys = HashMap::new();

        for item in &req.items {
            desired_keys.insert(item.source_key.clone(), ());
            let mut payload = item.zotero_data.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("collections".to_string(), json!([collection_key]));
            }
            if let Some((existing, _)) = existing_by_source.get(&item.source_key) {
                let ex_sha =
                    extract_extra_field(&existing.extra, "zk-ref-open-sha256").unwrap_or("");
                let new_title = payload.get("title").and_then(Value::as_str).unwrap_or("");
                let new_url = payload.get("url").and_then(Value::as_str).unwrap_or("");
                if ex_sha == item.sha256 && existing.title == new_title && existing.url == new_url {
                    unchanged += 1;
                } else {
                    to_update.push((
                        item.source_key.clone(),
                        existing.key.clone(),
                        existing.version,
                        payload,
                    ));
                }
            } else {
                to_add.push((item.source_key.clone(), payload));
            }
        }

        let mut to_contract: Vec<(String, ZoteroItemSummary)> = Vec::new();
        for (src, (existing, _)) in &existing_by_source {
            if !desired_keys.contains_key(src) {
                to_contract.push((src.clone(), existing.clone()));
            }
        }

        let sample_adds = to_add.iter().take(10).map(|(k, _)| k.clone()).collect();
        let sample_updates = to_update
            .iter()
            .take(10)
            .map(|(k, _, _, _)| k.clone())
            .collect();
        let sample_contracts = to_contract
            .iter()
            .take(10)
            .map(|(k, _)| k.clone())
            .collect();

        if req.dry_run {
            return Ok(PublishReport {
                dry_run: true,
                endpoint: self.config.web_api_url.clone(),
                collection_key,
                desired_count: req.items.len(),
                existing_count: existing_items.len(),
                added: to_add.len(),
                updated: to_update.len(),
                unchanged,
                contracted: to_contract.len(),
                batches_sent: 0,
                sample_adds,
                sample_updates,
                sample_contracts,
            });
        }

        let mut batches_sent = 0usize;
        let base = self.config.web_api_url.trim_end_matches('/');

        for chunk in to_add.chunks(ZOTERO_WRITE_BATCH_LIMIT) {
            let bodies: Vec<Value> = chunk.iter().map(|(_, v)| v.clone()).collect();
            let write_token = Uuid::new_v4().simple().to_string();
            let url = format!("{base}{}/items", target.api_prefix());
            let resp = self
                .http
                .post(&url)
                .header("Zotero-API-Version", "3")
                .header("Zotero-API-Key", api_key)
                .header("Zotero-Write-Token", &write_token)
                .json(&bodies)
                .send()
                .await
                .map_err(|e| ZoteroError::Transport(format!("POST {url}: {e}")))?;
            let resp = check_status(resp, false).await?;
            let backoff = parse_u64_header(resp.headers(), "backoff");
            let parsed: Value =
                read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, "decode POST batch").await?;
            if let Some(failed) = parsed.get("failed").and_then(Value::as_object) {
                if !failed.is_empty() {
                    return Err(ZoteroError::Transport(format!(
                        "Zotero POST batch reported {} failures: {failed:?}",
                        failed.len()
                    )));
                }
            }
            batches_sent += 1;
            if let Some(secs) = backoff {
                tokio::time::sleep(Duration::from_secs(secs.min(30))).await;
            }
        }

        for (_, item_key, version, payload) in &to_update {
            let url = format!("{base}{}/items/{item_key}", target.api_prefix());
            let resp = self
                .http
                .patch(&url)
                .header("Zotero-API-Version", "3")
                .header("Zotero-API-Key", api_key)
                .header("If-Unmodified-Since-Version", version.to_string())
                .json(payload)
                .send()
                .await
                .map_err(|e| ZoteroError::Transport(format!("PATCH {url}: {e}")))?;
            let _ = check_status(resp, false).await?;
            batches_sent += 1;
        }

        for (_, existing) in &to_contract {
            let url = format!("{base}{}/items/{}", target.api_prefix(), existing.key);
            let remaining_cols: Vec<String> = existing
                .collections
                .iter()
                .filter(|c| c.as_str() != collection_key)
                .cloned()
                .collect();
            let mut tags: Vec<Value> = existing.tags.iter().map(|t| json!({ "tag": t })).collect();
            if !existing.tags.iter().any(|t| t == "zk-ref-open:contracted") {
                tags.push(json!({ "tag": "zk-ref-open:contracted" }));
            }
            let patch = json!({
                "collections": remaining_cols,
                "tags": tags,
            });
            let resp = self
                .http
                .patch(&url)
                .header("Zotero-API-Version", "3")
                .header("Zotero-API-Key", api_key)
                .header("If-Unmodified-Since-Version", existing.version.to_string())
                .json(&patch)
                .send()
                .await
                .map_err(|e| ZoteroError::Transport(format!("PATCH contract {url}: {e}")))?;
            let _ = check_status(resp, false).await?;
            batches_sent += 1;
        }

        Ok(PublishReport {
            dry_run: false,
            endpoint: self.config.web_api_url.clone(),
            collection_key,
            desired_count: req.items.len(),
            existing_count: existing_items.len(),
            added: to_add.len(),
            updated: to_update.len(),
            unchanged,
            contracted: to_contract.len(),
            batches_sent,
            sample_adds,
            sample_updates,
            sample_contracts,
        })
    }

    async fn resolve_sync_partition(
        &self,
        target: &LibraryTarget,
    ) -> Result<(String, bool, String), ZoteroError> {
        let probe_path = format!("{}/items/top", target.api_prefix());
        let probe_params = [
            ("format", "versions".to_string()),
            ("limit", "1".to_string()),
        ];
        match self.config.endpoint_mode {
            EndpointMode::WebOnly => Ok((
                self.config.web_api_url.trim_end_matches('/').to_string(),
                false,
                "web".to_string(),
            )),
            EndpointMode::LocalOnly => {
                let base = self.config.local_api_url.trim_end_matches('/').to_string();
                let resp = self
                    .send_get(&base, &probe_path, &probe_params, None, true)
                    .await?;
                let partition = resp
                    .headers()
                    .get("zotero-server-id")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| format!("local:{s}"))
                    .unwrap_or_else(|| "local:default".to_string());
                Ok((base, true, partition))
            }
            EndpointMode::LocalFirst => {
                let local_base = self.config.local_api_url.trim_end_matches('/').to_string();
                if let Ok(resp) = self
                    .send_get(&local_base, &probe_path, &probe_params, None, true)
                    .await
                {
                    let partition = resp
                        .headers()
                        .get("zotero-server-id")
                        .and_then(|v| v.to_str().ok())
                        .map(|s| format!("local:{s}"))
                        .unwrap_or_else(|| "local:default".to_string());
                    return Ok((local_base, true, partition));
                }
                Ok((
                    self.config.web_api_url.trim_end_matches('/').to_string(),
                    false,
                    "web".to_string(),
                ))
            }
        }
    }

    async fn resolve_collection_key_web(
        &self,
        web_base: &str,
        target: &LibraryTarget,
        name: &str,
    ) -> Result<String, ZoteroError> {
        let path = format!("{}/collections", target.api_prefix());
        let resp = self
            .send_get(
                web_base,
                &path,
                &[("format", "json".to_string()), ("limit", "100".to_string())],
                None,
                false,
            )
            .await?;
        let cols: Vec<Value> =
            read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, "decode collections").await?;
        for col in cols {
            let summary = ZoteroCollectionSummary {
                key: col
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                version: col.get("version").and_then(Value::as_u64).unwrap_or(0),
                name: col
                    .pointer("/data/name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                parent_collection: col
                    .pointer("/data/parentCollection")
                    .and_then(Value::as_str)
                    .map(String::from),
            };
            if summary.name == name && !summary.key.is_empty() {
                return Ok(summary.key);
            }
        }
        Err(ZoteroError::NotFound(format!(
            "Zotero collection '{name}' not found under {}",
            target.api_prefix()
        )))
    }

    async fn fetch_all_collection_items_web(
        &self,
        web_base: &str,
        target: &LibraryTarget,
        collection_key: &str,
    ) -> Result<Vec<(ZoteroItemSummary, Value)>, ZoteroError> {
        let mut all = Vec::new();
        let mut start = 0usize;
        let path = format!(
            "{}/collections/{collection_key}/items/top",
            target.api_prefix()
        );
        loop {
            let resp = self
                .send_get(
                    web_base,
                    &path,
                    &[
                        ("format", "json".to_string()),
                        ("limit", "100".to_string()),
                        ("start", start.to_string()),
                    ],
                    None,
                    false,
                )
                .await?;
            let batch: Vec<Value> =
                read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, "decode collection items")
                    .await?;
            let n = batch.len();
            for raw in batch {
                let summary = parse_item_summary(&raw);
                all.push((summary, raw));
            }
            if n < 100 {
                break;
            }
            start += n;
        }
        Ok(all)
    }

    async fn get_with_endpoint(
        &self,
        path: &str,
        params: &[(&str, String)],
        if_modified_since_version: Option<u64>,
    ) -> Result<(String, Response), ZoteroError> {
        match self.config.endpoint_mode {
            EndpointMode::WebOnly => {
                let base = self.config.web_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(base, path, params, if_modified_since_version, false)
                    .await?;
                Ok((base.to_string(), resp))
            }
            EndpointMode::LocalOnly => {
                let base = self.config.local_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(base, path, params, if_modified_since_version, true)
                    .await?;
                Ok((base.to_string(), resp))
            }
            EndpointMode::LocalFirst => {
                let local_base = self.config.local_api_url.trim_end_matches('/');
                if let Ok(resp) = self
                    .send_get(local_base, path, params, if_modified_since_version, true)
                    .await
                {
                    return Ok((local_base.to_string(), resp));
                }
                let web_base = self.config.web_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(web_base, path, params, if_modified_since_version, false)
                    .await?;
                Ok((web_base.to_string(), resp))
            }
        }
    }

    async fn send_get(
        &self,
        base: &str,
        path: &str,
        params: &[(&str, String)],
        if_modified_since_version: Option<u64>,
        is_local: bool,
    ) -> Result<Response, ZoteroError> {
        let url = format!("{base}{path}");
        let mut req = self
            .http
            .get(&url)
            .header("Zotero-API-Version", "3")
            .query(params);
        if !is_local {
            if let Some(key) = self.config.api_key.as_deref().filter(|k| !k.is_empty()) {
                req = req.header("Zotero-API-Key", key);
            }
        }
        if let Some(ver) = if_modified_since_version {
            req = req.header("If-Modified-Since-Version", ver.to_string());
        }
        let resp = req
            .send()
            .await
            .map_err(|e| ZoteroError::Transport(format!("GET {url}: {e}")))?;
        check_status(resp, is_local).await
    }
}

async fn read_bounded_bytes(
    mut resp: Response,
    limit: usize,
    context: &str,
) -> Result<Vec<u8>, ZoteroError> {
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| ZoteroError::Transport(format!("{context}: {e}")))?
    {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(ZoteroError::Transport(format!(
                "{context}: response exceeded {limit}-byte limit"
            )));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_bounded_text(
    resp: Response,
    limit: usize,
    context: &str,
) -> Result<String, ZoteroError> {
    let bytes = read_bounded_bytes(resp, limit, context).await?;
    String::from_utf8(bytes)
        .map_err(|e| ZoteroError::Transport(format!("{context}: invalid UTF-8: {e}")))
}

async fn read_bounded_json<T: serde::de::DeserializeOwned>(
    resp: Response,
    limit: usize,
    context: &str,
) -> Result<T, ZoteroError> {
    let bytes = read_bounded_bytes(resp, limit, context).await?;
    serde_json::from_slice(&bytes).map_err(|e| ZoteroError::Transport(format!("{context}: {e}")))
}

async fn check_status(resp: Response, is_local: bool) -> Result<Response, ZoteroError> {
    let status = resp.status();
    if status.is_success() || status == StatusCode::NOT_MODIFIED {
        return Ok(resp);
    }
    let headers = resp.headers().clone();
    let body = read_bounded_text(resp, MAX_ZOTERO_ERROR_BODY_BYTES, "read error body")
        .await
        .unwrap_or_default();
    match status {
        StatusCode::UNAUTHORIZED => Err(ZoteroError::Unauthorized(body)),
        StatusCode::FORBIDDEN => Err(ZoteroError::Forbidden {
            local_api_disabled: is_local,
            message: body,
        }),
        StatusCode::NOT_FOUND => Err(ZoteroError::NotFound(body)),
        StatusCode::PRECONDITION_FAILED => {
            if is_local && body.to_ascii_lowercase().contains("server-id") {
                Err(ZoteroError::ServerIdMismatch)
            } else {
                Err(ZoteroError::VersionConflict {
                    current_version: parse_u64_header(&headers, "last-modified-version"),
                    message: body,
                })
            }
        }
        StatusCode::PRECONDITION_REQUIRED => Err(ZoteroError::ServerIdMismatch),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
            let retry = parse_u64_header(&headers, "retry-after")
                .or_else(|| parse_u64_header(&headers, "backoff"))
                .unwrap_or(5);
            Err(ZoteroError::RateLimited {
                retry_after_secs: retry,
            })
        }
        other => Err(ZoteroError::Transport(format!("HTTP {other}: {body}"))),
    }
}

fn resolve_cursor_for_partition(
    cursors: &std::collections::BTreeMap<String, u64>,
    partition: &str,
) -> Option<u64> {
    cursors.get(partition).copied()
}

fn parse_u64_header(headers: &HeaderMap<HeaderValue>, name: &str) -> Option<u64> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn parse_item_summary(raw: &Value) -> ZoteroItemSummary {
    let data = raw.get("data").unwrap_or(raw);
    let creators = data
        .get("creators")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    if let Some(name) = c.get("name").and_then(Value::as_str) {
                        Some(name.to_string())
                    } else {
                        let last = c.get("lastName").and_then(Value::as_str).unwrap_or("");
                        let first = c.get("firstName").and_then(Value::as_str).unwrap_or("");
                        let full = format!("{first} {last}").trim().to_string();
                        if full.is_empty() { None } else { Some(full) }
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let tags = data
        .get("tags")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|t| t.get("tag").and_then(Value::as_str).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let collections = data
        .get("collections")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| c.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    ZoteroItemSummary {
        key: raw
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        version: raw.get("version").and_then(Value::as_u64).unwrap_or(0),
        item_type: data
            .get("itemType")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: data
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        creators,
        date: data
            .get("date")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        url: data
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        doi: data
            .get("DOI")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        tags,
        collections,
        extra: data
            .get("extra")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_debug_redacts_api_key_and_enforces_bounds() {
        let cfg = ZoteroConfig {
            api_key: Some("super-secret-zotero-key".to_string()),
            user_id: Some("19230089".to_string()),
            ..ZoteroConfig::default()
        };
        assert!(cfg.validate().is_ok());
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("super-secret-zotero-key"));
        assert!(dbg.contains("<redacted>"));

        let bad = ZoteroConfig {
            max_concurrency: 99,
            ..ZoteroConfig::default()
        };
        assert!(matches!(bad.validate(), Err(ZoteroError::InvalidConfig(_))));
    }

    #[test]
    fn library_target_supports_user_and_group_paths() {
        let u = LibraryTarget::User {
            user_id: "19230089".to_string(),
        };
        assert!(u.validate().is_ok());
        assert_eq!(u.api_prefix(), "/users/19230089");

        let g = LibraryTarget::Group {
            group_id: "5551234".to_string(),
        };
        assert!(g.validate().is_ok());
        assert_eq!(g.api_prefix(), "/groups/5551234");

        let bad = LibraryTarget::User {
            user_id: "not-numeric".to_string(),
        };
        assert!(matches!(bad.validate(), Err(ZoteroError::InvalidConfig(_))));
    }

    #[test]
    fn cursor_lookup_partitions_web_and_local_server_ids() {
        let mut cursors = std::collections::BTreeMap::new();
        cursors.insert("web".to_string(), 100);
        cursors.insert("local:srv-a".to_string(), 12);
        assert_eq!(resolve_cursor_for_partition(&cursors, "web"), Some(100));
        assert_eq!(
            resolve_cursor_for_partition(&cursors, "local:srv-a"),
            Some(12)
        );
        // Different local server ID must never inherit srv-a's cursor.
        assert_eq!(resolve_cursor_for_partition(&cursors, "local:srv-b"), None);
    }
}
