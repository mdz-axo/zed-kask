//! Offline loopback HTTP integration tests for `hkask-zotero` covering:
//! - 50-item batching, `Zotero-Write-Token`, `If-Unmodified-Since-Version` PATCH,
//!   and non-destructive contractions (`zk-ref-open:contracted`)
//! - `sync_collection_delta` multi-page pagination (>100 items) and `304 Not Modified`
//! - `LocalFirst` -> `Web` fallback when local desktop port is unreachable

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use hkask_zotero::{
    CorpusBinding, EndpointMode, LibraryTarget, PublishItemPayload, PublishManifestRequest,
    PublishMode, SearchQuery, ZoteroClient, ZoteroConfig, ZoteroSubscription,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn web_test_client(base_url: String) -> ZoteroClient {
    ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::WebOnly,
        api_key: Some("test-key".to_string()),
        web_api_url: base_url,
        ..ZoteroConfig::default()
    })
    .unwrap()
}

fn test_user_target() -> LibraryTarget {
    LibraryTarget::User {
        user_id: "19230089".to_string(),
    }
}

#[derive(Debug, Clone)]
struct RecordedReq {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: String,
}

async fn spawn_mock_server<F>(handler: F) -> (String, Arc<Mutex<Vec<RecordedReq>>>)
where
    F: Fn(&RecordedReq) -> (u16, Vec<(&'static str, String)>, String) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);
    let handler = Arc::new(handler);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let rec = Arc::clone(&recorded_clone);
            let h = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;

                loop {
                    let n = match stream.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let head_str = String::from_utf8_lossy(&buf[..pos]);
                            for line in head_str.lines().skip(1) {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if buf.len() >= end + content_len {
                            break;
                        }
                    }
                }

                let Some(end) = header_end else { return };
                let head_str = String::from_utf8_lossy(&buf[..end - 4]);
                let mut lines = head_str.lines();
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut headers = BTreeMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let body = String::from_utf8_lossy(&buf[end..end + content_len]).to_string();
                let req = RecordedReq {
                    method,
                    path,
                    headers,
                    body,
                };
                let (status, resp_headers, resp_body) = h(&req);
                rec.lock().unwrap().push(req);

                let reason = match status {
                    200 => "OK",
                    204 => "No Content",
                    304 => "Not Modified",
                    _ => "Error",
                };
                let mut out = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    resp_body.len()
                );
                for (k, v) in resp_headers {
                    out.push_str(&format!("{k}: {v}\r\n"));
                }
                out.push_str("\r\n");
                out.push_str(&resp_body);
                let _ = stream.write_all(out.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    (format!("http://{addr}"), recorded)
}

#[tokio::test]
async fn publish_manifest_batches_50_updates_and_contracts_non_destructively() {
    let (base_url, recorded) = spawn_mock_server(|req| {
        if req.method == "GET" && req.path.starts_with("/users/19230089/collections?") {
            return (
                200,
                vec![],
                json!([{"key":"COL00001","version":5,"data":{"name":"zk-ref-open"}}]).to_string(),
            );
        }
        if req.method == "GET" && req.path.contains("/collections/COL00001/items/top") {
            return (
                200,
                vec![],
                json!([
                    {
                        "key": "UPD00001",
                        "version": 11,
                        "data": {
                            "itemType": "document",
                            "title": "Old Title",
                            "url": "",
                            "tags": [{"tag": "zk-ref-open"}],
                            "collections": ["COL00001"],
                            "extra": "zk-ref-open-source: mod.md\nzk-ref-open-sha256: oldsha"
                        }
                    },
                    {
                        "key": "CON00001",
                        "version": 12,
                        "data": {
                            "itemType": "document",
                            "title": "Retired",
                            "url": "",
                            "tags": [{"tag": "zk-ref-open"}],
                            "collections": ["COL00001", "KEEP0001"],
                            "extra": "zk-ref-open-source: retired.md\nzk-ref-open-sha256: deadsha"
                        }
                    }
                ])
                .to_string(),
            );
        }
        if req.method == "POST" && req.path == "/users/19230089/items" {
            return (
                200,
                vec![],
                json!({"successful": {"0": {}}, "unchanged": {}, "failed": {}}).to_string(),
            );
        }
        if req.method == "PATCH" && req.path.starts_with("/users/19230089/items/") {
            return (204, vec![], String::new());
        }
        (404, vec![], "not found".to_string())
    })
    .await;

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::WebOnly,
        user_id: Some("19230089".to_string()),
        api_key: Some("test-key".to_string()),
        web_api_url: base_url,
        ..ZoteroConfig::default()
    })
    .unwrap();

    // 55 new items + 1 updated item (mod.md); retired.md is absent -> contracted.
    let mut items = Vec::new();
    for i in 0..55 {
        let src = format!("doc-{i:02}.md");
        items.push(PublishItemPayload {
            source_key: src.clone(),
            sha256: format!("sha-{i:02}"),
            license: "operator_owned".to_string(),
            zotero_data: json!({
                "itemType": "document",
                "title": format!("Doc {i}"),
                "url": "",
                "extra": format!("zk-ref-open-source: {src}\nzk-ref-open-sha256: sha-{i:02}"),
                "tags": [{"tag": "zk-ref-open"}],
                "collections": []
            }),
        });
    }
    items.push(PublishItemPayload {
        source_key: "mod.md".to_string(),
        sha256: "newsha".to_string(),
        license: "operator_owned".to_string(),
        zotero_data: json!({
            "itemType": "document",
            "title": "New Title",
            "url": "",
            "extra": "zk-ref-open-source: mod.md\nzk-ref-open-sha256: newsha",
            "tags": [{"tag": "zk-ref-open"}],
            "collections": []
        }),
    });

    let target = LibraryTarget::User {
        user_id: "19230089".to_string(),
    };
    let report = client
        .publish_manifest_batch(
            &target,
            &PublishManifestRequest {
                collection_key: None,
                collection_name: Some("zk-ref-open".to_string()),
                mode: PublishMode::MetadataAndLinksOnly,
                dry_run: false,
                items,
            },
        )
        .await
        .unwrap();

    assert_eq!(report.added, 55);
    assert_eq!(report.updated, 1);
    assert_eq!(report.contracted, 1);
    // 2 POST batches (50 + 5) + 1 PATCH update + 1 PATCH contract = 4 write requests.
    assert_eq!(report.batches_sent, 4);

    let reqs = recorded.lock().unwrap();
    let posts: Vec<&RecordedReq> = reqs.iter().filter(|r| r.method == "POST").collect();
    assert_eq!(posts.len(), 2);
    assert!(posts[0].headers.contains_key("zotero-write-token"));
    assert_eq!(
        posts[0]
            .headers
            .get("zotero-api-version")
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        posts[0].headers.get("zotero-api-key").map(String::as_str),
        Some("test-key")
    );
    assert_eq!(
        serde_json::from_str::<Vec<serde_json::Value>>(&posts[0].body)
            .unwrap()
            .len(),
        50
    );
    assert_eq!(
        serde_json::from_str::<Vec<serde_json::Value>>(&posts[1].body)
            .unwrap()
            .len(),
        5
    );

    let contract_patch = reqs
        .iter()
        .find(|r| r.method == "PATCH" && r.path.ends_with("/CON00001"))
        .expect("contract patch");
    assert_eq!(
        contract_patch
            .headers
            .get("if-unmodified-since-version")
            .map(String::as_str),
        Some("12")
    );
    let patch_val: serde_json::Value = serde_json::from_str(&contract_patch.body).unwrap();
    assert_eq!(patch_val["collections"], json!(["KEEP0001"]));
    assert!(
        patch_val["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["tag"] == "zk-ref-open:contracted")
    );
}

#[tokio::test]
async fn sync_collection_delta_paginates_and_handles_304_not_modified() {
    let (base_url, _recorded) = spawn_mock_server(|req| {
        if req.headers.get("if-modified-since-version").map(String::as_str) == Some("99") {
            return (304, vec![("Last-Modified-Version", "99".to_string())], String::new());
        }
        let make_page = |range: std::ops::Range<usize>| {
            let items: Vec<_> = range
                .map(|i| json!({"key": format!("K{i:07}"), "version": 99, "data": {"itemType": "document", "title": format!("T{i}")}}))
                .collect();
            (
                200,
                vec![("Last-Modified-Version", "99".to_string())],
                serde_json::to_string(&items).unwrap(),
            )
        };
        if req.path.contains("start=0") {
            return make_page(0..100);
        }
        if req.path.contains("start=100") {
            return make_page(100..105);
        }
        (200, vec![], "[]".to_string())
    })
    .await;

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::WebOnly,
        web_api_url: base_url,
        ..ZoteroConfig::default()
    })
    .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut sub = ZoteroSubscription {
        subscription_id: "test-sub".to_string(),
        target: LibraryTarget::User {
            user_id: "19230089".to_string(),
        },
        collection_key: None,
        corpus_binding: CorpusBinding {
            entity_ref_prefix: "corpus:test:".to_string(),
            db_path: "/tmp/fine.db".to_string(),
            staging_dir: dir.path().display().to_string(),
        },
        license_policy: "d10_allowlist".to_string(),
        cursors: BTreeMap::new(),
        last_synced_at: None,
    };

    let first = client
        .sync_collection_delta(&sub, dir.path())
        .await
        .unwrap();
    assert!(!first.not_modified);
    assert_eq!(first.delta_item_count, 105);
    assert_eq!(first.new_version, Some(99));

    sub.cursors.insert("web".to_string(), 99);
    let second = client
        .sync_collection_delta(&sub, dir.path())
        .await
        .unwrap();
    assert!(second.not_modified);
    assert_eq!(second.delta_item_count, 0);
}

#[tokio::test]
async fn local_first_falls_back_to_web_when_local_port_unreachable() {
    let (web_url, _) = spawn_mock_server(|_req| {
        (
            200,
            vec![("Last-Modified-Version", "7".to_string())],
            json!([{"key":"WEB00001","version":7,"data":{"itemType":"book","title":"Fallback Hit"}}]).to_string(),
        )
    })
    .await;

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::LocalFirst,
        local_api_url: "http://127.0.0.1:1".to_string(),
        web_api_url: web_url.clone(),
        ..ZoteroConfig::default()
    })
    .unwrap();

    let res = client
        .search_items(
            &LibraryTarget::User {
                user_id: "19230089".to_string(),
            },
            &SearchQuery::default(),
        )
        .await
        .unwrap();
    assert_eq!(res.endpoint, web_url);
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].title, "Fallback Hit");
}

#[tokio::test]
async fn patch_412_maps_to_version_conflict_with_current_version() {
    let (base_url, _) = spawn_mock_server(|req| {
        if req.method == "GET" && req.path.contains("/collections/COL00001/items/top") {
            return (
                200,
                vec![],
                json!([{
                    "key": "UPD00001",
                    "version": 10,
                    "data": {
                        "itemType": "document",
                        "title": "Old",
                        "url": "",
                        "tags": [],
                        "collections": ["COL00001"],
                        "extra": "zk-ref-open-source: a.md\nzk-ref-open-sha256: old"
                    }
                }])
                .to_string(),
            );
        }
        if req.method == "PATCH" {
            return (
                412,
                vec![("Last-Modified-Version", "15".to_string())],
                "Item modified since version 10".to_string(),
            );
        }
        (404, vec![], "not found".to_string())
    })
    .await;

    let client = web_test_client(base_url);
    let err = client
        .publish_manifest_batch(
            &test_user_target(),
            &PublishManifestRequest {
                collection_key: Some("COL00001".to_string()),
                collection_name: None,
                mode: PublishMode::MetadataAndLinksOnly,
                dry_run: false,
                items: vec![PublishItemPayload {
                    source_key: "a.md".to_string(),
                    sha256: "new".to_string(),
                    license: "operator_owned".to_string(),
                    zotero_data: json!({
                        "itemType": "document",
                        "title": "New",
                        "url": "",
                        "extra": "zk-ref-open-source: a.md\nzk-ref-open-sha256: new",
                        "tags": [],
                        "collections": ["COL00001"]
                    }),
                }],
            },
        )
        .await
        .unwrap_err();

    match err {
        hkask_zotero::ZoteroError::VersionConflict {
            current_version, ..
        } => assert_eq!(current_version, Some(15)),
        other => panic!("expected VersionConflict, got {other:?}"),
    }
}

#[tokio::test]
async fn max_concurrency_bulkhead_caps_in_flight_requests() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let in_flight_clone = in_flight.clone();
    let max_seen_clone = max_seen.clone();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let cur_in_flight = in_flight_clone.clone();
            let cur_max = max_seen_clone.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let now = cur_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                cur_max.fetch_max(now, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                cur_in_flight.fetch_sub(1, Ordering::SeqCst);
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]";
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });

    let client = Arc::new(
        ZoteroClient::new(ZoteroConfig {
            endpoint_mode: EndpointMode::WebOnly,
            web_api_url: format!("http://{addr}"),
            max_concurrency: 2,
            ..ZoteroConfig::default()
        })
        .unwrap(),
    );

    let mut handles = Vec::new();
    for _ in 0..6 {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            c.search_items(
                &LibraryTarget::User {
                    user_id: "19230089".to_string(),
                },
                &SearchQuery::default(),
            )
            .await
            .unwrap()
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    assert!(
        max_seen.load(Ordering::SeqCst) <= 2,
        "expected max in-flight <= 2, observed {}",
        max_seen.load(Ordering::SeqCst)
    );
}

#[tokio::test]
async fn get_item_with_annotations_paginates_children_and_keeps_same_endpoint() {
    let (base_url, recorded) = spawn_mock_server(|req| {
        if req.path.starts_with("/users/19230089/items/ITEM0001?") {
            return (
                200,
                vec![],
                json!({
                    "key": "ITEM0001",
                    "version": 1,
                    "data": { "itemType": "journalArticle", "title": "Parent" }
                })
                .to_string(),
            );
        }
        if req
            .path
            .starts_with("/users/19230089/items/ITEM0001/children")
        {
            if req.path.contains("start=0") {
                let page1: Vec<Value> = (0..100)
                    .map(|i| json!({ "key": format!("N{i:04}"), "data": { "itemType": "note" } }))
                    .collect();
                return (200, vec![], Value::Array(page1).to_string());
            }
            if req.path.contains("start=100") {
                let page2: Vec<Value> = (0..15)
                    .map(|i| {
                        json!({ "key": format!("A{i:04}"), "data": { "itemType": "annotation" } })
                    })
                    .collect();
                return (200, vec![], Value::Array(page2).to_string());
            }
        }
        (404, vec![], "not found".to_string())
    })
    .await;

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::LocalFirst,
        local_api_url: "http://127.0.0.1:1/api".to_string(),
        web_api_url: base_url.clone(),
        ..ZoteroConfig::default()
    })
    .unwrap();

    let result = client
        .get_item_with_annotations(
            &LibraryTarget::User {
                user_id: "19230089".to_string(),
            },
            "ITEM0001",
        )
        .await
        .unwrap();
    assert_eq!(result.endpoint, base_url);
    assert_eq!(result.notes.len(), 100);
    assert_eq!(result.annotations.len(), 15);
    assert_eq!(recorded.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn publish_manifest_preserves_existing_collections_paginates_collections_and_retries_429() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let patch_attempts = Arc::new(AtomicUsize::new(0));
    let patch_attempts_clone = patch_attempts.clone();

    let (base_url, recorded) = spawn_mock_server(move |req| {
        if req.method == "GET" && req.path.starts_with("/users/19230089/collections?") {
            if req.path.contains("start=0") {
                let page1: Vec<Value> = (0..100)
                    .map(|i| json!({ "key": format!("C{i:06}"), "version": 1, "data": { "name": format!("other-{i}") } }))
                    .collect();
                return (200, vec![], Value::Array(page1).to_string());
            }
            if req.path.contains("start=100") {
                return (
                    200,
                    vec![],
                    json!([{ "key": "COL99999", "version": 1, "data": { "name": "target-col" } }])
                        .to_string(),
                );
            }
        }
        if req.method == "GET"
            && req
                .path
                .starts_with("/users/19230089/collections/COL99999/items/top")
        {
            return (
                200,
                vec![],
                json!([{
                    "key": "EXIST001",
                    "version": 7,
                    "data": {
                        "itemType": "document",
                        "title": "Old Title",
                        "url": "",
                        "extra": "zk-ref-open-source: keep.md\nzk-ref-open-sha256: old",
                        "tags": [],
                        "collections": ["OTHER111", "COL99999"]
                    }
                }])
                .to_string(),
            );
        }
        if req.method == "PATCH" && req.path == "/users/19230089/items/EXIST001" {
            let n = patch_attempts_clone.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                return (
                    429,
                    vec![("Retry-After", "0".to_string())],
                    "rate limited".to_string(),
                );
            }
            return (
                204,
                vec![("Backoff", "0".to_string())],
                String::new(),
            );
        }
        (404, vec![], "not found".to_string())
    })
    .await;

    let client = web_test_client(base_url);
    let report = client
        .publish_manifest_batch(
            &test_user_target(),
            &PublishManifestRequest {
                collection_key: None,
                collection_name: Some("target-col".to_string()),
                mode: PublishMode::MetadataAndLinksOnly,
                dry_run: false,
                items: vec![PublishItemPayload {
                    source_key: "keep.md".to_string(),
                    sha256: "new".to_string(),
                    license: "cc_open".to_string(),
                    zotero_data: json!({
                        "itemType": "document",
                        "title": "New Title",
                        "url": "",
                        "extra": "zk-ref-open-source: keep.md\nzk-ref-open-sha256: new",
                        "tags": [],
                        "collections": ["COL99999"]
                    }),
                }],
            },
        )
        .await
        .unwrap();

    assert_eq!(report.collection_key, "COL99999");
    assert_eq!(report.updated, 1);
    assert_eq!(patch_attempts.load(Ordering::SeqCst), 2);

    let reqs = recorded.lock().unwrap();
    let patch_req = reqs
        .iter()
        .find(|r| r.method == "PATCH")
        .expect("PATCH recorded");
    let patch_json: Value = serde_json::from_str(&patch_req.body).unwrap();
    let cols: Vec<&str> = patch_json["collections"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(cols, vec!["OTHER111", "COL99999"]);
}

#[tokio::test]
async fn sync_collection_delta_handles_mid_pagination_304_and_enforces_max_pages() {
    let (base_url_304, _) = spawn_mock_server(|req| {
        if req.path.contains("start=0") {
            let page1: Vec<Value> = (0..100)
                .map(|i| json!({ "key": format!("K{i:04}"), "version": 1, "data": { "title": "T" } }))
                .collect();
            return (
                200,
                vec![("Last-Modified-Version", "50".to_string())],
                Value::Array(page1).to_string(),
            );
        }
        (304, vec![], String::new())
    })
    .await;

    let staging = tempfile::tempdir().unwrap();
    let sub = ZoteroSubscription {
        subscription_id: "mid-304".to_string(),
        target: LibraryTarget::User {
            user_id: "19230089".to_string(),
        },
        collection_key: Some("COL00001".to_string()),
        corpus_binding: CorpusBinding {
            entity_ref_prefix: "corpus:test:".to_string(),
            db_path: "/tmp/test.db".to_string(),
            staging_dir: staging.path().display().to_string(),
        },
        license_policy: "d10_allowlist".to_string(),
        cursors: BTreeMap::new(),
        last_synced_at: None,
    };

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::WebOnly,
        web_api_url: base_url_304,
        ..ZoteroConfig::default()
    })
    .unwrap();
    let res = client
        .sync_collection_delta(&sub, staging.path())
        .await
        .unwrap();
    assert!(!res.not_modified);
    assert_eq!(res.delta_item_count, 100);

    // Now test MAX_SYNC_PAGES cap: always return 100 items so pagination would never end.
    let full_page = Value::Array(
        (0..100)
            .map(|i| json!({ "key": format!("P{i:04}"), "version": 1, "data": { "title": "X" } }))
            .collect(),
    )
    .to_string();
    let (base_url_cap, _) = spawn_mock_server(move |_| (200, vec![], full_page.clone())).await;
    let capped_client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::WebOnly,
        web_api_url: base_url_cap,
        ..ZoteroConfig::default()
    })
    .unwrap();
    let err = capped_client
        .sync_collection_delta(&sub, staging.path())
        .await
        .unwrap_err();
    assert!(
        matches!(err, hkask_zotero::ZoteroError::Transport(ref msg) if msg.contains("maximum page limit")),
        "expected max page limit Transport error, got {err:?}"
    );
}

#[tokio::test]
async fn local_first_cooldown_skips_unreachable_local_on_second_call() {
    let (web_url, web_recorded) = spawn_mock_server(|_| (200, vec![], "[]".to_string())).await;

    // Bind a local listener that immediately drops connections (transport error),
    // and count how many times it was contacted.
    let local_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let local_hits_clone = local_hits.clone();
    let local_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = local_listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = local_listener.accept().await {
            local_hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(stream);
        }
    });

    let client = ZoteroClient::new(ZoteroConfig {
        endpoint_mode: EndpointMode::LocalFirst,
        local_api_url: format!("http://{local_addr}/api"),
        web_api_url: web_url,
        ..ZoteroConfig::default()
    })
    .unwrap();

    for _ in 0..3 {
        let resp = client
            .search_items(
                &LibraryTarget::User {
                    user_id: "19230089".to_string(),
                },
                &SearchQuery::default(),
            )
            .await
            .unwrap();
        assert!(resp.items.is_empty());
    }
    assert_eq!(web_recorded.lock().unwrap().len(), 3);
    assert_eq!(
        local_hits.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "local endpoint should be probed once then skipped during cooldown"
    );
}
