use serde_json::json;
use sqlx::PgPool;

use super::{Memory, MemoryResult, node_path};

#[test]
fn paths_do_not_collide_with_directory_syntax() {
    for path in [
        "",
        "/",
        "a//b",
        "a/",
        "[project]/b",
        "a/__summary__",
        "__no_content__",
    ] {
        assert!(node_path(path).is_err(), "{path}");
    }
    assert_eq!(node_path("/项目/技术选型").unwrap(), "项目/技术选型");
}

#[sqlx::test]
#[ignore = "requires PostgreSQL 15+ with DATABASE_URL and permission to create test databases"]
async fn browse_and_read(pool: PgPool) -> MemoryResult<()> {
    let store = Memory { pool };
    let body = "# Markdown\n\n正文\n".repeat(1000);
    store.create("project", Some("项目".into()), None).await?;
    store
        .create("project/A", Some("简介".into()), Some(body.clone()))
        .await?;
    store
        .create("project/A/计划", None, Some("任务".into()))
        .await?;
    store.create("project/B", None, None).await?;
    assert_eq!(
        store.list("/", 2).await?,
        json!({"[project]": {
            "__no_content__": true, "__summary__": "项目",
            "[A]": "简介", "B": {"__no_content__": true}
        }})
    );
    assert_eq!(
        store.list("project", 2).await?,
        json!({"[A]": {"__summary__": "简介", "计划": null}, "B": {"__no_content__": true}})
    );
    store.update("project/A", Some(None), None).await?;
    let result = store.read(&["project/A".into(), "project".into()]).await?;
    assert_eq!(
        serde_json::to_value(result)?,
        json!({"memories": [
            {"path":"project/A", "content":body}, {"path":"project", "content":null}
        ]})
    );
    assert_eq!(
        store.list("project", 1).await?,
        json!({"[A]":null,"B":{"__no_content__":true}})
    );
    Ok(())
}

#[sqlx::test]
#[ignore = "requires PostgreSQL 15+ with DATABASE_URL and permission to create test databases"]
async fn move_and_delete_subtrees(pool: PgPool) -> MemoryResult<()> {
    let store = Memory { pool };
    assert!(store.create("a/b", None, None).await.is_err());
    for path in ["a", "a/b", "a/b/c", "d"] {
        store.create(path, None, Some(path.into())).await?;
        assert!(store.create(path, None, None).await.is_err());
    }
    assert!(store.move_node("a", "/a/b/loop").await.is_err());
    assert!(store.move_node("a/b", "d").await.is_err());
    store.move_node("a/b", "d/new").await?;
    assert!(store.read(&["a/b/c".into()]).await.is_err());
    assert!(store.delete("d", false).await.is_err());
    let result = store.read(&["d/new/c".into()]).await?;
    assert_eq!(
        serde_json::to_value(result)?["memories"][0]["content"],
        "a/b/c"
    );
    assert_eq!(store.delete("d", true).await?, 3);
    store.create("d", None, None).await?;
    assert_eq!(store.list("d", 1).await?, json!({}));
    assert_eq!(
        store.list("/", 1).await?,
        json!({"a":null, "d":{"__no_content__":true}})
    );
    let deleted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM memory WHERE deleted_at IS NOT NULL")
            .fetch_one(&store.pool)
            .await?;
    assert_eq!(deleted, 3);
    Ok(())
}
