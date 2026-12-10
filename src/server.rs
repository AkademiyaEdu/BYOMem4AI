use std::{error::Error, path::PathBuf, sync::Arc};

use axum::Router;
use rmcp::{
    ServerHandler, ServiceExt,
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool_handler,
    transport::{
        stdio,
        streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        },
    },
};
use tokio::net::TcpListener;

use crate::{adapters::opencode::OpenCode, config::HttpConfig};

#[derive(Clone)]
pub struct McpServer {
    pub opencode: OpenCode,
}

impl McpServer {
    pub fn new(opencode_db_path: Option<PathBuf>) -> Self {
        Self {
            opencode: OpenCode::new(opencode_db_path),
        }
    }

    pub async fn serve_stdio(self) -> Result<(), Box<dyn Error>> {
        self.serve(stdio()).await?.waiting().await?;
        Ok(())
    }

    pub async fn serve_http(self, http: HttpConfig) -> Result<(), Box<dyn Error>> {
        let listener = TcpListener::bind(http.listen).await?;
        let mut config = StreamableHttpServerConfig::default().enforce_origin_validation();
        let ip = http.listen.ip();
        if !ip.is_unspecified() {
            config.allowed_hosts.push(ip.to_string());
        }
        config.allowed_hosts.extend(http.allowed_hosts);
        let shutdown = config.cancellation_token.clone();
        let service = StreamableHttpService::new(
            move || Ok(self.clone()),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let app = Router::new().route_service("/mcp", service);

        eprintln!(
            "BYOMem4AI listening on http://{}/mcp",
            listener.local_addr()?
        );
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = tokio::signal::ctrl_c().await;
                shutdown.cancel();
            })
            .await?;
        Ok(())
    }
}

#[tool_handler]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("BYOMem4AI", env!("CARGO_PKG_VERSION")))
    }
}
