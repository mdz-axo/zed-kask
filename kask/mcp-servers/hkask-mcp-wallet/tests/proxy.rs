//! Custody regression: the MCP child is a proxy and sends only typed tool
//! calls to the editor-hosted engine. No seed or DB passphrase crosses IPC.

use std::sync::Arc;

use hkask_inference::InferenceIpcClient;
use hkask_ipc_wire::inference_ipc::{
    InferenceMethod, InferenceOutcome, InferenceRequest, InferenceResponse,
};
use hkask_mcp_wallet::server::{WalletServer, WalletStatusParams};
use hkask_mcp_wallet::test_support::ApprovePort;
use hkask_types::WebID;
use rmcp::handler::server::wrapper::Parameters;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

#[tokio::test]
async fn wallet_status_is_proxied_without_key_material() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket_path = dir.path().join("wallet-ipc.sock");
    let listener = UnixListener::bind(&socket_path).expect("bind test IPC socket");

    let server_task = tokio::spawn(async move {
        // `InferenceIpcClient::connect` opens and drops a probe connection
        // before the real request.
        let (probe, _) = listener.accept().await.expect("accept probe");
        drop(probe);
        let (stream, _) = listener.accept().await.expect("accept");
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.expect("read request");
        assert!(!line.contains("wallet_db_passphrase"), "{line}");
        assert!(!line.contains("wallet_nut13_seed_hex"), "{line}");
        let request: InferenceRequest = serde_json::from_str(&line).expect("request JSON");
        assert!(matches!(request.method, InferenceMethod::WalletToolCall));
        assert_eq!(
            request.params.wallet_tool_name.as_deref(),
            Some("wallet_status")
        );
        let response = InferenceResponse {
            id: request.id,
            outcome: InferenceOutcome::WalletToolResult {
                result: json!({
                    "content": { "proxied": true },
                    "duration_ms": 1,
                    "usage": null,
                }),
            },
        };
        let mut stream = reader.into_inner();
        stream
            .write_all(serde_json::to_string(&response).expect("json").as_bytes())
            .await
            .expect("write response");
        stream.write_all(b"\n").await.expect("newline");
    });

    let client = InferenceIpcClient::connect(&socket_path)
        .await
        .expect("connect");
    let server = WalletServer::new_remote(
        WebID::new(),
        client,
        Arc::new(ApprovePort::new("approval", false)),
    );
    let text = server
        .wallet_status(Parameters(WalletStatusParams {}))
        .await
        .expect("proxied status");
    let value: Value = serde_json::from_str(&text).expect("status JSON");
    assert_eq!(value["content"]["proxied"], true);
    assert!(
        value["content"].get("content").is_none(),
        "remote wallet response must carry exactly one envelope: {value}"
    );
    server_task.await.expect("server task");
}
