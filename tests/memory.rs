use std::io::Write;

use rmcp::{
    RoleClient, ServiceExt, model::CallToolRequestParams, service::RunningService,
    transport::TokioChildProcess,
};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use tempfile::NamedTempFile;
use tokio::process::Command;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Client(RunningService<RoleClient, ()>);

impl Client {
    async fn start(pool: &PgPool) -> TestResult<Self> {
        // SQLx creates the isolated database; the real server runs its migrations.
        let url = pool.connect_options().to_url_lossy();
        let mut config = NamedTempFile::new()?;
        writeln!(config, "memory:\n  database_url: {}", json!(url.as_str()))?;
        let mut command = Command::new(env!("CARGO_BIN_EXE_byomem4ai"));
        command.arg("--config").arg(config.path());
        let client = ().serve(TokioChildProcess::new(command)?).await?;
        Ok(Self(client))
    }

    async fn call(&self, name: &'static str, args: Value) -> Result<Value, String> {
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

#[sqlx::test(migrations = false)]
#[ignore = "requires PostgreSQL 15+ with DATABASE_URL and permission to create test databases"]
async fn browse_and_read(pool: PgPool) -> TestResult {
    let client = Client::start(&pool).await?;
    let body = "# Markdown\n\n正文\n".repeat(1000);
    for args in [
        json!({"path":"project", "summary":"项目"}),
        json!({"path":"project/A", "summary":"简介", "content":body}),
        json!({"path":"project/A/计划", "content":"任务"}),
        json!({"path":"project/B"}),
    ] {
        client.call("create_memory", args).await?;
    }
    assert_eq!(
        client.call("list_memory", json!({})).await?,
        json!({"[project]": {
            "__no_content__": true, "__summary__": "项目",
            "[A]": "简介", "B": {"__no_content__": true}
        }})
    );
    assert_eq!(
        client
            .call("list_memory", json!({"path":"project"}))
            .await?,
        json!({"[A]": {"__summary__": "简介", "计划": null}, "B": {"__no_content__": true}})
    );
    client
        .call("update_memory", json!({"path":"project/A","summary":null}))
        .await?;
    assert_eq!(
        client
            .call("read_memory", json!({"paths":["project/A","project"]}))
            .await?,
        json!({"memories": [
            {"path":"project/A", "content":body}, {"path":"project", "content":null}
        ]})
    );
    assert_eq!(
        client
            .call("list_memory", json!({"path":"project","depth":1}))
            .await?,
        json!({"[A]":null,"B":{"__no_content__":true}})
    );
    client.0.cancel().await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires PostgreSQL 15+ with DATABASE_URL and permission to create test databases"]
async fn move_and_delete_subtrees(pool: PgPool) -> TestResult {
    let client = Client::start(&pool).await?;
    assert!(
        client
            .call("create_memory", json!({"path":"a/b"}))
            .await
            .is_err()
    );
    for path in ["a", "a/b", "a/b/c", "d"] {
        client
            .call("create_memory", json!({"path":path, "content":path}))
            .await?;
        assert!(
            client
                .call("create_memory", json!({"path":path}))
                .await
                .is_err()
        );
    }
    for args in [
        json!({"path":"a","destination":"/a/b/loop"}),
        json!({"path":"a/b","destination":"d"}),
    ] {
        assert!(client.call("move_memory", args).await.is_err());
    }
    client
        .call("move_memory", json!({"path":"a/b","destination":"d/new"}))
        .await?;
    assert!(
        client
            .call("read_memory", json!({"paths":["a/b/c"]}))
            .await
            .is_err()
    );
    assert!(
        client
            .call("delete_memory", json!({"path":"d"}))
            .await
            .is_err()
    );
    let result = client
        .call("read_memory", json!({"paths":["d/new/c"]}))
        .await?;
    assert_eq!(result["memories"][0]["content"], "a/b/c");
    client
        .call("delete_memory", json!({"path":"d","recursive":true}))
        .await?;
    client.call("create_memory", json!({"path":"d"})).await?;
    assert_eq!(
        client.call("list_memory", json!({"path":"d"})).await?,
        json!({})
    );
    assert_eq!(
        client.call("list_memory", json!({})).await?,
        json!({"a":null, "d":{"__no_content__":true}})
    );
    client.0.cancel().await?;

    // The MCP interface hides deleted nodes; check that the subtree is still recoverable.
    let deleted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM memory WHERE deleted_at IS NOT NULL")
            .fetch_one(&pool)
            .await?;
    assert_eq!(deleted, 3);
    Ok(())
}
