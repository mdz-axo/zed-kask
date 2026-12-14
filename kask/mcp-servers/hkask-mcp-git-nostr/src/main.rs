//! hkask-mcp-git-nostr — binary entrypoint.

#[tokio::main]
async fn main() -> Result<(), hkask_mcp_server::McpError> {
    hkask_mcp_git_nostr::run().await
}
