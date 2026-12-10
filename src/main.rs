mod adapters;
mod config;
mod server;
mod tools;

use config::Config;
use server::McpServer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(config) = Config::load()? else {
        return Ok(());
    };
    let server = McpServer::new(config.opencode_db_path);
    match config.http {
        Some(http) => server.serve_http(http).await?,
        None => server.serve_stdio().await?,
    }
    Ok(())
}
