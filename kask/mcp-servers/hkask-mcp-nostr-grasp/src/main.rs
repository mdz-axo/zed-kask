//! hkask-mcp-nostr-grasp — binary entrypoint.

#[tokio::main]
async fn main() -> Result<(), hkask_mcp_server::McpError> {
    hkask_mcp_nostr_grasp::run().await
}
