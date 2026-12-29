//! Concrete Zotero Local API v3 + Web API v3 HTTP client (5 public operations).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Client, Response, StatusCode};
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::manifest::extract_extra_field;
use crate::subscription::validate_subscription_id;
use crate::types::{
    CitationFormat, DeltaSyncResult, EndpointMode, ItemWithAnnotations, LibraryTarget,
    MAX_SYNC_PAGES, PublishManifestRequest, PublishReport, SearchQuery, SearchResponse,
    ZOTERO_WRITE_BATCH_LIMIT, ZoteroCollectionSummary, ZoteroConfig, ZoteroError,
    ZoteroItemSummary, ZoteroSubscription, validate_zotero_key,
};

const MAX_ZOTERO_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_ZOTERO_ERROR_BODY_BYTES: usize = 64 * 1024;
const MAX_TRANSIENT_RETRIES: usize = 2;
const MAX_RETRY_AFTER_SECS: u64 = 30;
const LOCAL_FALLBACK_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
pub struct ZoteroClient {
    config: ZoteroConfig,
    http: Client,
    semaphore: Arc<Semaphore>,
    local_cooldown_until: Arc<Mutex<Option<Instant>>>,
}

impl ZoteroClient {
    pub fn new(config: ZoteroConfig) -> Result<Self, ZoteroError> {
        config.validate()?;
        let semaphore = Arc::new(Semaphore::new(config.max_concurrency));
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(config.timeout_secs.min(10)))
            .timeout(Duration::from_secs(config.timeout_secs))
            .build()
            .map_err(|e| ZoteroError::Transport(format!("build HTTP client: {e}")))?;
        Ok(Self {
            config,
            http,
            semaphore,
            local_cooldown_until: Arc::new(Mutex::new(None)),
        })
    }

    pub fn config(&self) -> &ZoteroConfig {
        &self.config
    }

    fn local_in_cooldown(&self) -> bool {
        let mut guard = self
            .local_cooldown_until
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(until) = *guard {
            if Instant::now() < until {
                return true;
            }
            *guard = None;
        }
        false
    }

    fn record_local_failure(&self, err: &ZoteroError) {
        tracing::warn!(
            error = %err,
            cooldown_secs = LOCAL_FALLBACK_COOLDOWN.as_secs(),
            "Zotero Local API unavailable; falling back to Web API"
        );
        if matches!(err, ZoteroError::Transport(_)) {
            let mut guard = self
                .local_cooldown_until
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *guard = Some(Instant::now() + LOCAL_FALLBACK_COOLDOWN);
        }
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
                let col = validate_zotero_key(col, "collection_key")?;
                format!("{}/collections/{col}/items/top", target.api_prefix())
            }
            _ => format!("{}/items/top", target.api_prefix()),
        };

        let (endpoint, _is_local, resp) = self.get_with_endpoint(&path, &params, None).await?;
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
        let key = validate_zotero_key(item_key, "item_key")?;

        let item_path = format!("{}/items/{key}", target.api_prefix());
        let (endpoint, is_local, item_resp) = self
            .get_with_endpoint(&item_path, &[("format", "json".to_string())], None)
            .await?;
        let raw_item: Value =
            read_bounded_json(item_resp, MAX_ZOTERO_RESPONSE_BYTES, "decode item").await?;

        // Reuse the exact endpoint that served the parent item so LocalFirst
        // never splits parent and child reads across local and web servers.
        let children_path = format!("{}/items/{key}/children", target.api_prefix());
        let mut raw_children: Vec<Value> = Vec::new();
        let mut start = 0usize;
        let mut pages = 0usize;
        loop {
            if pages >= MAX_SYNC_PAGES {
                return Err(ZoteroError::Transport(format!(
                    "get_item_with_annotations exceeded maximum page limit ({MAX_SYNC_PAGES})"
                )));
            }
            let children_resp = self
                .send_get(
                    &endpoint,
                    &children_path,
                    &[
                        ("format", "json".to_string()),
                        ("limit", "100".to_string()),
                        ("start", start.to_string()),
                    ],
                    None,
                    is_local,
                )
                .await?;
            pages += 1;
            if children_resp.status() == StatusCode::NOT_MODIFIED {
                break;
            }
            let batch: Vec<Value> =
                read_bounded_json(children_resp, MAX_ZOTERO_RESPONSE_BYTES, "decode children")
                    .await?;
            let batch_len = batch.len();
            raw_children.extend(batch);
            if batch_len < 100 {
                break;
            }
            start += batch_len;
        }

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
        validate_subscription_id(&sub.subscription_id)?;
        sub.target.validate()?;
        let path = match &sub.collection_key {
            Some(col) if !col.trim().is_empty() => {
                let col = validate_zotero_key(col, "collection_key")?;
                format!("{}/collections/{col}/items/top", sub.target.api_prefix())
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
        let mut pages = 0usize;
        let mut new_version: Option<u64> = None;

        loop {
            if pages >= MAX_SYNC_PAGES {
                return Err(ZoteroError::Transport(format!(
                    "sync_collection_delta exceeded maximum page limit ({MAX_SYNC_PAGES})"
                )));
            }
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
            pages += 1;

            if new_version.is_none() {
                new_version = parse_u64_header(resp.headers(), "last-modified-version");
            }

            if resp.status() == StatusCode::NOT_MODIFIED {
                if start == 0 {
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
                break;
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
        let validated_keys: Vec<&str> = item_keys
            .iter()
            .map(|k| validate_zotero_key(k, "item_keys[]"))
            .collect::<Result<Vec<_>, _>>()?;
        let path = format!("{}/items", target.api_prefix());
        let params = vec![
            ("itemKey", validated_keys.join(",")),
            ("format", format.as_api_param().to_string()),
        ];
        let (_, _, resp) = self.get_with_endpoint(&path, &params, None).await?;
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
            (Some(k), _) if !k.trim().is_empty() => {
                validate_zotero_key(k, "collection_key")?.to_string()
            }
            (_, Some(name)) if !name.trim().is_empty() => {
                let resolved = self
                    .resolve_collection_key_web(web_base, target, name.trim())
                    .await?;
                validate_zotero_key(&resolved, "collection_key")?.to_string()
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
            if let Some((existing, _)) = existing_by_source.get(&item.source_key) {
                let ex_sha =
                    extract_extra_field(&existing.extra, "zk-ref-open-sha256").unwrap_or("");
                let new_title = payload.get("title").and_then(Value::as_str).unwrap_or("");
                let new_url = payload.get("url").and_then(Value::as_str).unwrap_or("");
                if ex_sha == item.sha256 && existing.title == new_title && existing.url == new_url {
                    unchanged += 1;
                } else {
                    // Preserve any other collections the item already belongs to
                    // and union-add the target collection_key without duplicates.
                    let mut merged_collections = existing.collections.clone();
                    if !merged_collections.iter().any(|c| c == &collection_key) {
                        merged_collections.push(collection_key.clone());
                    }
                    if let Some(obj) = payload.as_object_mut() {
                        obj.insert("collections".to_string(), json!(merged_collections));
                    }
                    to_update.push((
                        item.source_key.clone(),
                        existing.key.clone(),
                        existing.version,
                        payload,
                    ));
                }
            } else {
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("collections".to_string(), json!([collection_key]));
                }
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
                .send_post_batch(&url, api_key, &write_token, &bodies)
                .await?;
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
                tokio::time::sleep(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS))).await;
            }
        }

        for (_, item_key, version, payload) in &to_update {
            let item_key = validate_zotero_key(item_key, "item_key")?;
            let url = format!("{base}{}/items/{item_key}", target.api_prefix());
            let resp = self
                .send_patch(&url, api_key, *version, payload, "PATCH")
                .await?;
            let backoff = parse_u64_header(resp.headers(), "backoff");
            batches_sent += 1;
            if let Some(secs) = backoff {
                tokio::time::sleep(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS))).await;
            }
        }

        for (_, existing) in &to_contract {
            let item_key = validate_zotero_key(&existing.key, "item_key")?;
            let url = format!("{base}{}/items/{item_key}", target.api_prefix());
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
                .send_patch(&url, api_key, existing.version, &patch, "PATCH contract")
                .await?;
            let backoff = parse_u64_header(resp.headers(), "backoff");
            batches_sent += 1;
            if let Some(secs) = backoff {
                tokio::time::sleep(Duration::from_secs(secs.min(MAX_RETRY_AFTER_SECS))).await;
            }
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
                if !self.local_in_cooldown() {
                    let local_base = self.config.local_api_url.trim_end_matches('/').to_string();
                    match self
                        .send_get(&local_base, &probe_path, &probe_params, None, true)
                        .await
                    {
                        Ok(resp) => {
                            let partition = resp
                                .headers()
                                .get("zotero-server-id")
                                .and_then(|v| v.to_str().ok())
                                .map(|s| format!("local:{s}"))
                                .unwrap_or_else(|| "local:default".to_string());
                            return Ok((local_base, true, partition));
                        }
                        Err(err) => {
                            self.record_local_failure(&err);
                        }
                    }
                }
                Ok((
                    self.config.web_api_url.trim_end_matches('/').to_string(),
                    false,
                    "web".to_string(),
                ))
            }
        }
    }

    async fn fetch_web_json_page(
        &self,
        web_base: &str,
        path: &str,
        start: usize,
        pages: &mut usize,
        caller: &str,
        decode_ctx: &str,
    ) -> Result<Option<Vec<Value>>, ZoteroError> {
        if *pages >= MAX_SYNC_PAGES {
            return Err(ZoteroError::Transport(format!(
                "{caller} exceeded maximum page limit ({MAX_SYNC_PAGES})"
            )));
        }
        let resp = self
            .send_get(
                web_base,
                path,
                &[
                    ("format", "json".to_string()),
                    ("limit", "100".to_string()),
                    ("start", start.to_string()),
                ],
                None,
                false,
            )
            .await?;
        *pages += 1;
        if resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        read_bounded_json(resp, MAX_ZOTERO_RESPONSE_BYTES, decode_ctx)
            .await
            .map(Some)
    }

    async fn resolve_collection_key_web(
        &self,
        web_base: &str,
        target: &LibraryTarget,
        name: &str,
    ) -> Result<String, ZoteroError> {
        let path = format!("{}/collections", target.api_prefix());
        let mut start = 0usize;
        let mut pages = 0usize;
        loop {
            let Some(cols) = self
                .fetch_web_json_page(
                    web_base,
                    &path,
                    start,
                    &mut pages,
                    "resolve_collection_key_web",
                    "decode collections",
                )
                .await?
            else {
                break;
            };
            let batch_len = cols.len();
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
            if batch_len < 100 {
                break;
            }
            start += batch_len;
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
        let mut pages = 0usize;
        let path = format!(
            "{}/collections/{collection_key}/items/top",
            target.api_prefix()
        );
        loop {
            let Some(batch) = self
                .fetch_web_json_page(
                    web_base,
                    &path,
                    start,
                    &mut pages,
                    "fetch_all_collection_items_web",
                    "decode collection items",
                )
                .await?
            else {
                break;
            };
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
    ) -> Result<(String, bool, Response), ZoteroError> {
        match self.config.endpoint_mode {
            EndpointMode::WebOnly => {
                let base = self.config.web_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(base, path, params, if_modified_since_version, false)
                    .await?;
                Ok((base.to_string(), false, resp))
            }
            EndpointMode::LocalOnly => {
                let base = self.config.local_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(base, path, params, if_modified_since_version, true)
                    .await?;
                Ok((base.to_string(), true, resp))
            }
            EndpointMode::LocalFirst => {
                if !self.local_in_cooldown() {
                    let local_base = self.config.local_api_url.trim_end_matches('/');
                    match self
                        .send_get(local_base, path, params, if_modified_since_version, true)
                        .await
                    {
                        Ok(resp) => return Ok((local_base.to_string(), true, resp)),
                        Err(err) => {
                            self.record_local_failure(&err);
                        }
                    }
                }
                let web_base = self.config.web_api_url.trim_end_matches('/');
                let resp = self
                    .send_get(web_base, path, params, if_modified_since_version, false)
                    .await?;
                Ok((web_base.to_string(), false, resp))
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
        for attempt in 0..=MAX_TRANSIENT_RETRIES {
            let result = {
                let _permit =
                    self.semaphore.acquire().await.map_err(|_| {
                        ZoteroError::Transport("concurrency semaphore closed".into())
                    })?;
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
            };
            match result {
                Ok(resp) => return Ok(resp),
                Err(ZoteroError::RateLimited { retry_after_secs })
                    if attempt < MAX_TRANSIENT_RETRIES =>
                {
                    let sleep_secs = retry_after_secs.min(MAX_RETRY_AFTER_SECS);
                    tracing::warn!(
                        url = %url,
                        attempt = attempt + 1,
                        sleep_secs,
                        "Zotero GET transient 429/503; retrying after backoff"
                    );
                    tokio::time::sleep(Duration::from_secs(sleep_secs)).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!("retry loop always returns on final attempt")
    }

    async fn send_post_batch(
        &self,
        url: &str,
        api_key: &str,
        write_token: &str,
        bodies: &[Value],
    ) -> Result<Response, ZoteroError> {
        for attempt in 0..=MAX_TRANSIENT_RETRIES {
            let result = {
                let _permit =
                    self.semaphore.acquire().await.map_err(|_| {
                        ZoteroError::Transport("concurrency semaphore closed".into())
                    })?;
                let resp = self
                    .http
                    .post(url)
                    .header("Zotero-API-Version", "3")
                    .header("Zotero-API-Key", api_key)
                    .header("Zotero-Write-Token", write_token)
                    .json(bodies)
                    .send()
                    .await
                    .map_err(|e| ZoteroError::Transport(format!("POST {url}: {e}")))?;
                check_status(resp, false).await
            };
            match result {
                Ok(resp) => return Ok(resp),
                Err(ZoteroError::RateLimited { retry_after_secs })
                    if attempt < MAX_TRANSIENT_RETRIES =>
                {
                    sleep_transient_retry(url, "POST", attempt, retry_after_secs).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!("retry loop always returns on final attempt")
    }

    async fn send_patch(
        &self,
        url: &str,
        api_key: &str,
        version: u64,
        payload: &Value,
        context: &str,
    ) -> Result<Response, ZoteroError> {
        for attempt in 0..=MAX_TRANSIENT_RETRIES {
            let result = {
                let _permit =
                    self.semaphore.acquire().await.map_err(|_| {
                        ZoteroError::Transport("concurrency semaphore closed".into())
                    })?;
                let resp = self
                    .http
                    .patch(url)
                    .header("Zotero-API-Version", "3")
                    .header("Zotero-API-Key", api_key)
                    .header("If-Unmodified-Since-Version", version.to_string())
                    .json(payload)
                    .send()
                    .await
                    .map_err(|e| ZoteroError::Transport(format!("{context} {url}: {e}")))?;
                check_status(resp, false).await
            };
            match result {
                Ok(resp) => return Ok(resp),
                Err(ZoteroError::RateLimited { retry_after_secs })
                    if attempt < MAX_TRANSIENT_RETRIES =>
                {
                    sleep_transient_retry(url, context, attempt, retry_after_secs).await;
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!("retry loop always returns on final attempt")
    }
}

async fn sleep_transient_retry(url: &str, context: &str, attempt: usize, retry_after_secs: u64) {
    let sleep_secs = retry_after_secs.min(MAX_RETRY_AFTER_SECS);
    tracing::warn!(
        url = %url,
        context = %context,
        attempt = attempt + 1,
        sleep_secs,
        "Zotero transient 429/503; retrying after backoff"
    );
    tokio::time::sleep(Duration::from_secs(sleep_secs)).await;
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

    #[test]
    fn config_validates_web_and_local_api_urls_strictly() {
        for good_web in [
            "https://api.zotero.org",
            "http://127.0.0.1:8080",
            "http://localhost:8080",
            "http://[::1]:8080",
        ] {
            let cfg = ZoteroConfig {
                web_api_url: good_web.to_string(),
                ..ZoteroConfig::default()
            };
            assert!(cfg.validate().is_ok(), "expected web_api_url {good_web} ok");
        }
        for bad_web in [
            "http://localhost.evil.com",
            "http://api.zotero.org",
            "ftp://127.0.0.1:8080",
            "https://user:pass@api.zotero.org",
            "not-a-url",
        ] {
            let cfg = ZoteroConfig {
                web_api_url: bad_web.to_string(),
                ..ZoteroConfig::default()
            };
            assert!(
                matches!(cfg.validate(), Err(ZoteroError::InvalidConfig(_))),
                "expected web_api_url {bad_web} rejected"
            );
        }

        for good_local in [
            "http://localhost:23119/api",
            "http://127.0.0.1:23119/api",
            "http://[::1]:23119/api",
            "https://127.0.0.1:23119/api",
        ] {
            let cfg = ZoteroConfig {
                local_api_url: good_local.to_string(),
                ..ZoteroConfig::default()
            };
            assert!(
                cfg.validate().is_ok(),
                "expected local_api_url {good_local} ok"
            );
        }
        for bad_local in [
            "http://169.254.169.254/latest/meta-data",
            "http://localhost.evil.com/api",
            "http://user:pass@127.0.0.1:23119/api",
            "https://api.zotero.org",
            "file:///etc/passwd",
        ] {
            let cfg = ZoteroConfig {
                local_api_url: bad_local.to_string(),
                ..ZoteroConfig::default()
            };
            assert!(
                matches!(cfg.validate(), Err(ZoteroError::InvalidConfig(_))),
                "expected local_api_url {bad_local} rejected"
            );
        }

        let credential_url = ZoteroConfig {
            web_api_url: "https://user:pass@api.zotero.org".to_string(),
            ..ZoteroConfig::default()
        };
        let error = credential_url
            .validate()
            .expect_err("embedded credentials must be refused")
            .to_string();
        assert!(
            !error.contains("user:pass"),
            "error leaked URL credentials: {error}"
        );
    }

    #[test]
    fn validate_zotero_key_rejects_path_injection() {
        assert_eq!(
            validate_zotero_key("ABCD1234", "item_key").unwrap(),
            "ABCD1234"
        );
        for bad in [
            "",
            "   ",
            "../items",
            "ABCD/1234",
            "ABCD?x=1",
            &"A".repeat(33),
        ] {
            assert!(
                matches!(
                    validate_zotero_key(bad, "item_key"),
                    Err(ZoteroError::InvalidConfig(_))
                ),
                "expected key '{bad}' rejected"
            );
        }
    }
}
