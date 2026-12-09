mod adapters;
mod server;
mod tools;

use adapters::opencode::OpenCode;
use rmcp::{ServiceExt, transport::stdio};
use server::McpServer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = McpServer {
        opencode: OpenCode::from_env(),
    }
    .serve(stdio())
    .await?;
    server.waiting().await?;
    Ok(())
}
