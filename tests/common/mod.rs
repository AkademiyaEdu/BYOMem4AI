use std::io::Write;

use rmcp::{
    RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService,
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tempfile::NamedTempFile;
use tokio::process::Command;

pub type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct Client(pub RunningService<RoleClient, ()>);

impl Client {
    pub async fn configured(pool: &PgPool, extra: &str) -> TestResult<Self> {
        let url = pool.connect_options().to_url_lossy();
        let mut config = NamedTempFile::new()?;
        writeln!(
            config,
            "memory:\n  database_url: {}\n{extra}",
            json!(url.as_str())
        )?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_byomem4ai"));
        command
            .arg("--config")
            .arg(config.path())
            .env_remove("OPENCODE_DB_PATH");
        let client = ().serve(TokioChildProcess::new(command)?).await?;
        Ok(Self(client))
    }

    pub async fn call(&self, name: &'static str, args: Value) -> Result<Value, String> {
        let Value::Object(args) = args else {
            panic!("expected tool arguments to be an object");
        };
        let request = CallToolRequestParams::new(name).with_arguments(args);
        // Only an MCP tool error counts as an expected rejection in negative tests.
        let reply = self.0.call_tool(request).await.expect("MCP request failed");
        if reply.is_error == Some(true) {
            return Err(format!("{name}: {:?}", reply.content));
        }
        Ok(reply.structured_content.unwrap_or(Value::Null))
    }
}
