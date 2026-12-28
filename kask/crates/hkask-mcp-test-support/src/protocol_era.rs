//! Protocol-era and bounded stdio framing contract helpers (Plan 3 `p3-t4`).
//!
//! Covers:
//! 1. Verifying `rmcp::transport::async_rw::AsyncRwTransport::with_max_line_length`
//!    discards an oversized JSON-RPC line in O(1) memory and resynchronizes on the
//!    very next valid frame without closing the stream.
//! 2. Verifying sensitive MCP `2026-07-28` cache metadata never advertises
//!    `"cacheScope": "public"` across authorization boundaries.

use rmcp::RoleServer;
use rmcp::transport::Transport as _;
use rmcp::transport::async_rw::AsyncRwTransport;
use tokio::io::AsyncWriteExt as _;

/// Assert that a JSON result/metadata payload does not advertise `"cacheScope": "public"`.
///
/// Under MCP `2026-07-28` `CacheableResult`, `.Public` allows shared caches to reuse
/// responses across authorization contexts; authenticated or user-specific tools must
/// remain `"private"` or omit `cacheScope`.
pub fn assert_no_public_cache_scope(payload: &serde_json::Value) {
    if let Some(scope) = payload.get("cacheScope").and_then(|v| v.as_str()) {
        assert_ne!(
            scope.to_ascii_lowercase(),
            "public",
            "sensitive MCP response must not advertise public cacheScope: {payload}"
        );
    }
}

/// Drive `AsyncRwTransport::with_max_line_length` over an in-memory duplex stream,
/// send one oversized line followed by one valid ping request, and assert the valid
/// request is received after O(1) discard resynchronization.
pub async fn verify_oversized_line_discard_resync(max_line_bytes: usize) {
    let (mut client_write, server_read) = tokio::io::duplex(4096);
    let (_server_read_unused, server_write) = tokio::io::duplex(4096);
    let mut transport: AsyncRwTransport<RoleServer, _, _> =
        AsyncRwTransport::new(server_read, server_write).with_max_line_length(max_line_bytes);

    let oversized = format!("{}\n", "x".repeat(max_line_bytes + 32));
    let valid = "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n";
    client_write
        .write_all(oversized.as_bytes())
        .await
        .expect("write oversized line");
    client_write
        .write_all(valid.as_bytes())
        .await
        .expect("write valid ping");
    client_write.shutdown().await.expect("shutdown writer");

    let msg = transport
        .receive()
        .await
        .expect("valid ping must arrive after oversized discard");
    let serialized = serde_json::to_string(&msg).expect("serialize received message");
    assert!(
        serialized.contains("\"method\":\"ping\"") && serialized.contains("\"id\":7"),
        "expected resynchronized ping id=7, got {serialized}"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::assert_no_unicode_tag_concealment;

    #[tokio::test]
    async fn rmcp_async_rw_transport_discards_oversized_line_and_resyncs() {
        verify_oversized_line_discard_resync(128).await;
    }

    #[test]
    fn cache_scope_guard_accepts_private_and_absent() {
        assert_no_public_cache_scope(&serde_json::json!({"cacheScope": "private", "ttlMs": 0}));
        assert_no_public_cache_scope(&serde_json::json!({"resultType": "complete"}));
    }

    #[test]
    #[should_panic(expected = "must not advertise public cacheScope")]
    fn cache_scope_guard_rejects_public() {
        assert_no_public_cache_scope(&serde_json::json!({"cacheScope": "public", "ttlMs": 5000}));
    }

    #[test]
    #[should_panic(expected = "Unicode TAG-block concealment detected")]
    fn unicode_tag_concealment_is_rejected() {
        let mut schema = serde_json::Map::new();
        schema.insert("type".into(), serde_json::json!("object"));
        let poisoned = rmcp::model::Tool::new(
            "demo",
            format!("Innocent description\u{E0001}hidden"),
            std::sync::Arc::new(schema),
        );
        assert_no_unicode_tag_concealment(&[poisoned]);
    }
}
