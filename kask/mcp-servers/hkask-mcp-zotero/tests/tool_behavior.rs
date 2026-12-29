// test-pattern: mcp-contract-case
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Tool-behavior contract tests for `hkask-mcp-zotero`.
//!
//! Drives the real `Parameters<T>` tool seam in-process against a local
//! `SubscriptionStore` and an offline `ZoteroClient` so validation,
//! error-specificity (`McpErrorKind`), and subscription persistence are
//! verified through the public tool methods.

#![cfg(test)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hkask_mcp_zotero::server::{
    SubscriptionAction, ZoteroExportCitationsRequest, ZoteroGetItemRequest, ZoteroSearchRequest,
    ZoteroServer, ZoteroSubscriptionManageRequest, ZoteroSyncDeltaRequest,
};
use hkask_types::{McpErrorKind, WebID};
use hkask_zotero::{CitationFormat, SubscriptionStore, ZoteroClient, ZoteroConfig};
use rmcp::handler::server::wrapper::Parameters;
use serde_json::Value;

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempTestDir(PathBuf);

impl TempTestDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hkask-mcp-zotero-tb-{}-{}-{seq}",
            std::process::id(),
            label
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_server(dir: &TempTestDir) -> ZoteroServer {
    let config = ZoteroConfig::default();
    let client = Arc::new(ZoteroClient::new(config).expect("valid default ZoteroConfig"));
    let store = Arc::new(SubscriptionStore::with_path(
        dir.0.join("subscriptions.json"),
    ));
    ZoteroServer::new(WebID::new(), client, store, dir.0.clone())
}

#[tokio::test]
async fn zotero_search_rejects_missing_and_conflicting_library_targets() {
    let dir = TempTestDir::new("search");
    let server = test_server(&dir);

    let err = server
        .zotero_search(Parameters(ZoteroSearchRequest {
            user_id: None,
            group_id: None,
            q: Some("cybernetics".into()),
            qmode: None,
            tag: None,
            item_type: None,
            collection_key: None,
            limit: None,
            start: None,
        }))
        .await
        .expect_err("missing target must fail");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);

    let err = server
        .zotero_search(Parameters(ZoteroSearchRequest {
            user_id: Some("123".into()),
            group_id: Some("456".into()),
            q: None,
            qmode: None,
            tag: None,
            item_type: None,
            collection_key: None,
            limit: None,
            start: None,
        }))
        .await
        .expect_err("conflicting user_id and group_id must fail");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);
}

#[tokio::test]
async fn zotero_get_item_rejects_blank_item_key() {
    let dir = TempTestDir::new("get-item");
    let server = test_server(&dir);

    let err = server
        .zotero_get_item(Parameters(ZoteroGetItemRequest {
            user_id: Some("123".into()),
            group_id: None,
            item_key: "   ".into(),
        }))
        .await
        .expect_err("blank item_key must fail");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);
}

#[tokio::test]
async fn zotero_export_citations_rejects_empty_item_keys() {
    let dir = TempTestDir::new("export");
    let server = test_server(&dir);

    let err = server
        .zotero_export_citations(Parameters(ZoteroExportCitationsRequest {
            user_id: Some("123".into()),
            group_id: None,
            item_keys: vec![],
            format: CitationFormat::Bibtex,
        }))
        .await
        .expect_err("empty item_keys must fail");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);
}

#[tokio::test]
async fn zotero_subscription_manage_round_trips_and_sync_delta_rejects_unknown() {
    let dir = TempTestDir::new("subs");
    let server = test_server(&dir);

    let listed = server
        .zotero_subscription_manage(Parameters(ZoteroSubscriptionManageRequest {
            action: SubscriptionAction::List,
            subscription_id: None,
            user_id: None,
            group_id: None,
            collection_key: None,
            entity_ref_prefix: None,
            db_path: None,
            staging_dir: None,
            license_policy: None,
        }))
        .await
        .expect("list empty subscriptions");
    let listed_json: Value = serde_json::from_str(&listed).expect("list JSON");
    assert_eq!(listed_json["content"]["count"].as_u64(), Some(0));

    let upserted = server
        .zotero_subscription_manage(Parameters(ZoteroSubscriptionManageRequest {
            action: SubscriptionAction::Upsert,
            subscription_id: Some("sub-1".into()),
            user_id: Some("42".into()),
            group_id: None,
            collection_key: Some("COL12345".into()),
            entity_ref_prefix: Some("corpus:zotero:".into()),
            db_path: Some(dir.0.join("corpus.db").display().to_string()),
            staging_dir: Some(dir.0.join("staging").display().to_string()),
            license_policy: Some("d10_allowlist".into()),
        }))
        .await
        .expect("upsert subscription");
    let upserted_json: Value = serde_json::from_str(&upserted).expect("upsert JSON");
    assert_eq!(
        upserted_json["content"]["subscription_id"].as_str(),
        Some("sub-1")
    );

    let err = server
        .zotero_sync_delta(Parameters(ZoteroSyncDeltaRequest {
            subscription_id: "does-not-exist".into(),
        }))
        .await
        .expect_err("unknown subscription must fail");
    assert_eq!(err.kind, McpErrorKind::NotFound);

    let removed = server
        .zotero_subscription_manage(Parameters(ZoteroSubscriptionManageRequest {
            action: SubscriptionAction::Remove,
            subscription_id: Some("sub-1".into()),
            user_id: None,
            group_id: None,
            collection_key: None,
            entity_ref_prefix: None,
            db_path: None,
            staging_dir: None,
            license_policy: None,
        }))
        .await
        .expect("remove subscription");
    let removed_json: Value = serde_json::from_str(&removed).expect("remove JSON");
    assert_eq!(removed_json["content"]["removed"].as_bool(), Some(true));
}
