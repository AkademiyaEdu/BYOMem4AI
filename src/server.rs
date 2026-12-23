use std::{collections::BTreeMap, error::Error, sync::Arc};

use axum::http::request::Parts;
use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, tool::ToolCallContext},
    model::{
        CacheScope, CallToolRequestParams, CallToolResponse, DiscoverResult, Implementation,
        InitializeRequestParams, InitializeResult, ListToolsResult, PaginatedRequestParams,
        ProtocolVersion, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool_handler,
    transport::{
        stdio,
        streamable_http_server::{
            StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
        },
    },
};
use tokio::{net::TcpListener, task::JoinSet};

use crate::{
    adapters::opencode::OpenCode,
    api, auth,
    config::{HttpConfig, McpConfig, SearchConfig, SourceConfig, TokenConfig},
    memory::Memory,
    search::Search,
};

#[derive(Clone)]
pub struct McpServer {
    pub sources: Arc<BTreeMap<String, OpenCode>>,
    memory: Option<Memory>,
    pub search: Option<Arc<Search>>,
    mcp: Arc<McpConfig>,
    tool_router: Arc<ToolRouter<Self>>,
}

impl McpServer {
    pub fn new(
        sources: BTreeMap<String, SourceConfig>,
        memory: Option<Memory>,
        search: Option<SearchConfig>,
        mcp: McpConfig,
    ) -> Result<Self, Box<dyn Error>> {
        let sources = sources
            .into_iter()
            .map(|(name, source)| {
                let SourceConfig::OpenCode {
                    db_path,
                    blobs_dir,
                    exclude_agents,
                } = source;
                let adapter = OpenCode::new(name.clone(), db_path, blobs_dir, exclude_agents);
                (name, adapter)
            })
            .collect::<BTreeMap<_, _>>();
        let sources = Arc::new(sources);
        let search = match search {
            Some(config) => {
                let store = memory
                    .as_ref()
                    .ok_or("search requires memory.database_url")?;
                Some(Search::start(config, store, sources.clone())?)
            }
            None => None,
        };
        Ok(Self {
            tool_router: Arc::new(Self::tool_router(
                memory.is_some(),
                search.as_deref(),
                sources.keys().collect(),
            )),
            sources,
            mcp: Arc::new(mcp),
            memory,
            search,
        })
    }

    fn profile<'a>(&'a self, context: &'a RequestContext<RoleServer>) -> &'a McpConfig {
        context
            .extensions
            .get::<Parts>()
            .and_then(|parts| parts.extensions.get::<Arc<McpConfig>>())
            .unwrap_or(&self.mcp)
    }

    async fn instructions(&self, context: &RequestContext<RoleServer>) -> Option<String> {
        let paths = &self.profile(context).instructions;
        if paths.is_empty() {
            return None;
        }

        // Keep the server reachable even when its instruction nodes need repair.
        let Some(memory) = &self.memory else {
            eprintln!("MCP instructions require memory.database_url");
            return None;
        };
        let nodes = match memory.read_available(paths).await {
            Ok(nodes) => nodes,
            Err(err) => {
                eprintln!("Failed to load MCP instructions: {err}");
                return None;
            }
        };
        let text = nodes
            .memories
            .into_iter()
            .filter_map(|node| node.content)
            .filter(|body| !body.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        (!text.is_empty()).then_some(text)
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

    pub async fn serve_http(
        self,
        http: HttpConfig,
        tokens: BTreeMap<String, TokenConfig>,
    ) -> Result<(), Box<dyn Error>> {
        if http.listen.is_empty() {
            return Err("http.listen must contain at least one address".into());
        }
        let mut config = StreamableHttpServerConfig::default().enforce_origin_validation();
        for addr in &http.listen {
            let ip = addr.ip();
            if !ip.is_unspecified() {
                config.allowed_hosts.push(ip.to_string());
            }
        }
        config.allowed_hosts.extend(http.allowed_hosts);
        let defaults = self.mcp.clone();
        let app = api::router(self.clone(), config.allowed_hosts.clone());
        let shutdown = config.cancellation_token.clone();
        let service = StreamableHttpService::new(
            move || Ok(self.clone()),
            Arc::new(LocalSessionManager::default()),
            config,
        );
        let app = app.route_service("/mcp", service);
        let app = auth::protect(app, http.auth, &http.listen, tokens, &defaults)?;

        let mut listeners = Vec::new();
        for addr in http.listen {
            let listener = TcpListener::bind(addr)
                .await
                .map_err(|err| format!("Cannot bind {addr}: {err}"))?;
            listeners.push(listener);
        }

        let mut servers = JoinSet::new();
        for listener in listeners {
            eprintln!(
                "BYOMem4AI listening on http://{}/mcp",
                listener.local_addr()?
            );
            let app = app.clone();
            let stop = shutdown.clone().cancelled_owned();
            servers.spawn(async move {
                axum::serve(listener, app)
                    .with_graceful_shutdown(stop)
                    .await
            });
        }

        tokio::select! {
            signal = tokio::signal::ctrl_c() => signal?,
            Some(result) = servers.join_next() => result??,
        }
        shutdown.cancel();
        while let Some(result) = servers.join_next().await {
            result??;
        }
        Ok(())
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for McpServer {
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let excluded = &self.profile(&context).exclude_tools;
        let mut tools = self.tool_router.list_all();
        tools.retain(|tool| !excluded.contains(tool.name.as_ref()));
        let mut result = ListToolsResult::with_all_items(tools);
        if context
            .protocol_version()
            .is_some_and(|v| v >= ProtocolVersion::V_2026_07_28)
        {
            result.ttl_ms = Some(0);
            result.cache_scope = Some(CacheScope::Private);
        }
        Ok(result)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        if self
            .profile(&context)
            .exclude_tools
            .contains(request.name.as_ref())
        {
            return Err(McpError::invalid_params("tool not found", None));
        }
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("BYOMem4AI", env!("CARGO_PKG_VERSION")))
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, McpError> {
        context.peer.set_peer_info(request.clone());
        let mut result = self.negotiate_initialize(&request)?;
        result.instructions = self.instructions(&context).await;
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, McpError> {
        let mut result = DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        );
        result.instructions = self.instructions(&context).await;
        Ok(result)
    }
}
