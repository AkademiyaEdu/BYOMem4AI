use rmcp::{
    ServerHandler,
    model::{Implementation, ServerCapabilities, ServerConfig},
    tool_handler,
};

use crate::adapters::opencode::OpenCode;

#[derive(Clone)]
pub(super) struct McpServer {
    pub(super) opencode: OpenCode,
}

#[tool_handler]
impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("BYOMem4AI", env!("CARGO_PKG_VERSION")))
    }
}
