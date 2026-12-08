use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
    transport::stdio,
};
use serde::Deserialize;

#[derive(Deserialize, schemars::JsonSchema)]
struct HelloArgs {
    #[schemars(length(min = 1))]
    name: String,
}

#[derive(Clone)]
struct HelloServer;

#[tool_router]
impl HelloServer {
    #[tool(description = "Return a greeting for the given name.")]
    async fn hello(&self, Parameters(HelloArgs { name }): Parameters<HelloArgs>) -> CallToolResult {
        if name.is_empty() {
            return CallToolResult::error(vec![ContentBlock::text("name must not be empty")]);
        }

        CallToolResult::success(vec![ContentBlock::text(format!("Hello, {name}!"))])
    }
}

#[tool_handler]
impl ServerHandler for HelloServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("BYOMem4AI", env!("CARGO_PKG_VERSION")))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    HelloServer.serve(stdio()).await?.waiting().await?;
    Ok(())
}
