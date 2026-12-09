mod server;
mod tools;

use rmcp::{ServiceExt, transport::stdio};
use server::McpServer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let server = McpServer.serve(stdio()).await?;
    server.waiting().await?;
    Ok(())
}
