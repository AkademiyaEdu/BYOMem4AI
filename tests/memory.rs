mod common;

use common::{Client, TestResult};
use jiff::Timestamp;
use serde_json::json;
use sqlx::PgPool;

impl Client {
    async fn start(pool: &PgPool) -> TestResult<Self> {
        // SQLx creates the isolated database; the real server runs its migrations.
        Self::configured(pool, "").await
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
        client.call("write", args).await?;
    }
    assert_eq!(
        client
            .call("list", json!({"queries":[{}, {"path":"project"}]}))
            .await?,
        json!({"catalogs": [
            {"path": "/", "catalog": {"[project]": {
                "__no_content__": true, "__summary__": "项目",
                "[A]": "简介", "B": {"__no_content__": true}
            }}},
            {"path": "project", "catalog": {
                "[A]": {"__summary__": "简介", "计划": null}, "B": {"__no_content__": true}
            }}
        ]})
    );
    client
        .call("write", json!({"path":"project/A","summary":null}))
        .await?;
    let result = client
        .call("read", json!({"paths":["project/A","project"]}))
        .await?;
    let memories = result["memories"].as_array().unwrap();
    assert_eq!(memories.len(), 2);
    assert_eq!(memories[0]["path"], "project/A");
    assert_eq!(memories[0]["content"], body);
    assert_eq!(memories[1]["path"], "project");
    assert_eq!(memories[1].get("content"), Some(&json!(null)));
    for node in memories {
        let created: Timestamp = node["created_at"].as_str().unwrap().parse()?;
        let updated: Timestamp = node["updated_at"].as_str().unwrap().parse()?;
        assert!(created <= updated);
    }
    assert_eq!(
        client
            .call("list", json!({"queries":[{"path":"project","depth":1}]}),)
            .await?,
        json!({"catalogs": [
            {"path":"project", "catalog":{"[A]":null,"B":{"__no_content__":true}}}
        ]})
    );
    client.0.cancel().await?;
    Ok(())
}

#[sqlx::test(migrations = false)]
#[ignore = "requires PostgreSQL 15+ with DATABASE_URL and permission to create test databases"]
async fn move_and_delete_subtrees(pool: PgPool) -> TestResult {
    let client = Client::start(&pool).await?;
    assert!(client.call("write", json!({"path":"a/b"})).await.is_err());
    for path in ["a", "a/b", "a/b/c", "d"] {
        client
            .call("write", json!({"path":path, "content":path}))
            .await?;
        client.call("write", json!({"path":path})).await?;
    }
    for args in [
        json!({"path":"a","destination":"/a/b/loop"}),
        json!({"path":"a/b","destination":"d"}),
    ] {
        assert!(client.call("move", args).await.is_err());
    }
    client
        .call("move", json!({"path":"a/b","destination":"d/new"}))
        .await?;
    assert!(
        client
            .call("read", json!({"paths":["a/b/c"]}))
            .await
            .is_err()
    );
    assert!(client.call("delete", json!({"path":"d"})).await.is_err());
    let result = client.call("read", json!({"paths":["d/new/c"]})).await?;
    assert_eq!(result["memories"][0]["content"], "a/b/c");
    client
        .call("delete", json!({"path":"d","recursive":true}))
        .await?;
    client.call("write", json!({"path":"d"})).await?;
    assert_eq!(
        client
            .call("list", json!({"queries":[{"path":"d"}, {}]}))
            .await?,
        json!({"catalogs": [
            {"path":"d", "catalog":{}},
            {"path":"/", "catalog":{"a":null, "d":{"__no_content__":true}}}
        ]})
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
