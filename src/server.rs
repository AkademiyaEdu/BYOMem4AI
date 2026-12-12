use std::{collections::BTreeMap, error::Error, sync::Arc};

use axum::Router;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::router::tool::ToolRouter,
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

use crate::{
    adapters::opencode::OpenCode,
    auth,
    config::{HttpConfig, SourceConfig},
    memory::Memory,
};

#[derive(Clone)]
pub struct McpServer {
    sources: Arc<BTreeMap<String, OpenCode>>,
    memory: Option<Memory>,
    tool_router: Arc<ToolRouter<Self>>,
}

impl McpServer {
    pub fn new(sources: BTreeMap<String, SourceConfig>, memory: Option<Memory>) -> Self {
        let sources = sources
            .into_iter()
            .map(|(name, source)| {
                let SourceConfig::OpenCode { db_path } = source;
                let adapter = OpenCode::new(name.clone(), db_path);
                (name, adapter)
            })
            .collect();
        Self {
            sources: Arc::new(sources),
            tool_router: Arc::new(Self::tool_router(memory.is_some())),
            memory,
        }
    }

    pub fn memory(&self) -> Result<&Memory, &'static str> {
        self.memory
            .as_ref()
            .ok_or("Set memory.database_url in YAML to enable long-term memory")
    }

    pub fn source(&self, name: &str) -> Result<&OpenCode, String> {
        if self.sources.is_empty() {
            return Err(
                "No memory sources configured. Set sources in YAML or OPENCODE_DB_PATH".into(),
            );
        }
        self.sources.get(name).ok_or_else(|| {
            let available = self
                .sources
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            format!("Unknown memory source {name:?}; configured sources: {available}")
        })
    }

    pub async fn serve_stdio(self) -> Result<(), Box<dyn Error>> {
        self.serve(stdio()).await?.waiting().await?;
        Ok(())
    }

    pub async fn serve_http(self, http: HttpConfig) -> Result<(), Box<dyn Error>> {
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
        let app = auth::protect(app, http.auth, ip)?;
        let listener = TcpListener::bind(http.listen).await?;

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

#[tool_handler(router = self.tool_router)]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("BYOMem4AI", env!("CARGO_PKG_VERSION")))
    }
}
