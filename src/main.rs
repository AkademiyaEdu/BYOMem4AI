mod opencode;
mod server;
mod tools;

use std::{env, path::PathBuf};

use rmcp::{ServiceExt, transport::stdio};
use server::McpServer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let opencode_db_path = env::var_os("OPENCODE_DB_PATH")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let server = McpServer { opencode_db_path }.serve(stdio()).await?;
    server.waiting().await?;
    Ok(())
}
