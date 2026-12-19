mod adapters;
mod api;
mod auth;
mod config;
mod memory;
mod search;
mod server;
#[cfg(test)]
mod tests;
mod tools;
mod types;

use config::Config;
use server::McpServer;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(config) = Config::load()? else {
        return Ok(());
    };
    let memory = match config.memory {
        Some(memory) => {
            Some(memory::Memory::connect(&memory.database_url, config.search.is_some()).await?)
        }
        None => None,
    };
    let server = McpServer::new(config.sources, memory, config.search, config.mcp)?;
    match config.http {
        Some(http) => server.serve_http(http).await?,
        None => server.serve_stdio().await?,
    }
    Ok(())
}
