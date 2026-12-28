//! hkask-mcp-zotero — binary entrypoint.

#[tokio::main]
async fn main() -> Result<(), hkask_mcp_server::McpError> {
    hkask_mcp_zotero::run().await
}
