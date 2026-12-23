mod common;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, StatusCode, header::RETRY_AFTER},
    response::IntoResponse,
    routing::post,
};
use common::{Client, TestResult};
use serde_json::{Value, json};
use sqlx::{Connection, PgPool, SqliteConnection};
use tempfile::NamedTempFile;
use tokio::{
    net::TcpListener,
    sync::Notify,
    time::{Instant, sleep, timeout},
};

async fn search(client: &Client, args: Value) -> TestResult<Value> {
    timeout(Duration::from_secs(10), async {
        loop {
            match client.call("search", args.clone()).await {
                Err(e) if e.contains("still building") => sleep(Duration::from_millis(25)).await,
                reply => return reply,
            }
        }
    })
    .await?
    .map_err(Into::into)
}

#[sqlx::test]
#[ignore = "requires PostgreSQL with pgvector and permission to create test databases"]
async fn startup_snapshot(pool: PgPool) -> TestResult {
    sqlx::raw_sql(
        "CREATE EXTENSION vector;
         INSERT INTO memory(name, summary, content) VALUES
            ('project', '项目', 'needle'), ('dreams', NULL, NULL);
         INSERT INTO memory(parent_id, name, content)
            VALUES (memory_id('dreams'), 'night', 'needle dream');",
    )
    .execute(&pool)
    .await?;
    let file = NamedTempFile::new()?;
    let mut db = SqliteConnection::connect(file.path().to_str().unwrap()).await?;
    sqlx::raw_sql(
        r#"CREATE TABLE session_v2(id TEXT, title TEXT, revert TEXT);
           CREATE TABLE session_message(id TEXT, session_id TEXT, seq INTEGER, type TEXT, time_created INTEGER, data TEXT);
           CREATE TABLE session_part(message_id TEXT, ordinal INTEGER, type TEXT, data TEXT);
           INSERT INTO session_v2 VALUES ('s', 'Title', NULL);
           INSERT INTO session_message VALUES
             ('a','s',1,'user',0,'{"text":"other"}'),
             ('i1','s',2,'idle',0,'{"outcome":"succeeded"}'),
             ('b','s',5,'user',0,'{"text":"question"}'),
             ('c','s',7,'assistant',0,'{"content":[{"type":"text","text":"inline needle"},{"type":"tool","name":"excluded"}]}'),
             ('i2','s',9,'idle',0,'{"outcome":"succeeded"}'),
             ('d','s',10,'user',0,'{"text":"excluded open"}');
           INSERT INTO session_part VALUES ('c',1,'reasoning','{"text":"excluded"}');"#
    ).execute(&mut db).await?;
    sqlx::query("INSERT INTO session_part VALUES ('c', 2, 'text', $1)")
        .bind(json!({"text": "字".repeat(900)}).to_string())
        .execute(&mut db)
        .await?;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let api = Router::new().route(
        "/v1/embeddings",
        post(move |headers: HeaderMap, body: Bytes| async move {
            assert_eq!(headers["authorization"], "Bearer test-key");
            let req: Value = serde_json::from_slice(&body).unwrap();
            let input = req["input"].as_array().unwrap();
            log.lock().unwrap().push(req.clone());
            // Deliberately reverse the provider's response order.
            let data: Vec<_> = input
                .iter()
                .enumerate()
                .rev()
                .map(|(i, text)| {
                    let vector = if text.as_str().unwrap().contains("needle") {
                        [1, 0]
                    } else {
                        [0, 1]
                    };
                    json!({"index":i, "embedding":vector})
                })
                .collect();
            json!({"data":data}).to_string()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let config = format!(
        "search:\n  base_url: http://{}/v1/\n  model: test\n  api_key: test-key\n  default_exclude: {{path: [dreams]}}\nsources:\n  one: {{type: opencode, db_path: {1}}}\n  two: {{type: opencode, db_path: {1}}}",
        listener.local_addr()?,
        file.path().display()
    );
    let api = tokio::spawn(async move { axum::serve(listener, api).await });
    let args =
        json!({"query":"needle","conversations":3,"memories":3,"include":{"source":["one"]}});
    let client = Client::configured(&pool, &config).await?;
    assert!(
        client
            .call("search", json!({"query":"needle"}))
            .await
            .is_err()
    );
    let hits = search(&client, args.clone()).await?;
    assert_eq!(hits["conversations"].as_array().unwrap().len(), 2);
    let first = &hits["conversations"][0];
    assert_eq!(first["message_id"], "b");
    assert_eq!(first["source"], "one");
    assert!(first["preview"].as_str().unwrap().contains("inline needle"));
    assert_eq!(hits["memories"].as_array().unwrap().len(), 1);
    assert_eq!(hits["memories"][0]["path"], "project");
    assert!(hits.get("dreams").is_none());
    {
        let log = requests.lock().unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0]["model"], "test");
        assert!(!log[0].to_string().contains("excluded"));
        assert_eq!(log[1]["input"], json!(["needle"]));
    }
    client.0.cancel().await?;
    requests.lock().unwrap().clear();
    let client = Client::configured(&pool, &config).await?;
    let hits = search(
        &client,
        json!({"query":"needle","memories":1,"include":{"path":["dreams"]},"conversations":5}),
    )
    .await?;
    assert_eq!(hits["memories"][0]["path"], "dreams/night");
    assert_eq!(hits["conversations"].as_array().unwrap().len(), 4);
    assert_eq!(requests.lock().unwrap().len(), 1);
    client.call("delete", json!({"path":"project"})).await?;
    client.0.cancel().await?;
    sqlx::query(r#"UPDATE session_v2 SET revert = '{"messageID":"b"}'"#)
        .execute(&mut db)
        .await?;
    let client = Client::configured(&pool, &config).await?;
    let hits = search(&client, args).await?;
    assert_eq!(hits["memories"], json!([]));
    assert_eq!(hits["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(hits["conversations"][0]["message_id"], "a");
    assert_eq!(requests.lock().unwrap().len(), 2);
    client.0.cancel().await?;
    api.abort();
    Ok(())
}

#[sqlx::test]
#[ignore = "requires PostgreSQL with pgvector and permission to create test databases"]
async fn resume_after_bad_batch(pool: PgPool) -> TestResult {
    sqlx::raw_sql(
        "CREATE EXTENSION vector;
         INSERT INTO memory(name, content) SELECT 'n' || i, 'body' FROM generate_series(1, 40) i;",
    )
    .execute(&pool)
    .await?;
    let sent = Arc::new(AtomicUsize::new(0));
    let counter = sent.clone();
    let app = Router::new().route(
        "/embeddings",
        post(move |body: Bytes| async move {
            let request: Value = serde_json::from_slice(&body).unwrap();
            let size = request["input"].as_array().unwrap().len();
            let offset = counter.fetch_add(size, Ordering::Relaxed);
            let data: Vec<_> = (0..size)
                .map(|i| {
                    // Either batch can arrive first. Fail only the initial short batch.
                    let index = if size == 8 && offset < 40 { 0 } else { i };
                    json!({"index":index, "embedding":[1,0]})
                })
                .collect();
            json!({"data":data}).to_string()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let config = format!(
        "search:\n  base_url: http://{}\n  model: example",
        listener.local_addr()?
    );
    let api = tokio::spawn(async move { axum::serve(listener, app).await });
    let args = json!({"query":"body","memories":1});
    let client = Client::configured(&pool, &config).await?;
    let err = search(&client, args.clone()).await.unwrap_err();
    assert!(err.to_string().contains("indexing failed"), "{err}");
    assert_eq!(sent.load(Ordering::Relaxed), 40);
    client.0.cancel().await?;
    let client = Client::configured(&pool, &config).await?;
    let hits = search(&client, args).await?;
    assert_eq!(hits["memories"].as_array().unwrap().len(), 1);
    // 8 uncached inputs and one search query.
    assert_eq!(sent.load(Ordering::Relaxed), 49);
    client.0.cancel().await?;
    api.abort();
    Ok(())
}

#[sqlx::test]
#[ignore = "requires PostgreSQL with pgvector and permission to create test databases"]
async fn concurrent_batches_share_rate_limit(pool: PgPool) -> TestResult {
    sqlx::raw_sql(
        "CREATE EXTENSION vector;
         INSERT INTO memory(name, content) SELECT 'n' || i, 'body' FROM generate_series(1, 7) i;",
    )
    .execute(&pool)
    .await?;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let release = Arc::new(Notify::new());
    let app = Router::new().route(
        "/embeddings",
        post(move |body: Bytes| {
            let release = release.clone();
            let log = log.clone();
            async move {
                let request: Value = serde_json::from_slice(&body).unwrap();
                let inputs = request["input"].as_array().unwrap();
                let attempt = {
                    let mut log = log.lock().unwrap();
                    log.push((Instant::now(), inputs.clone()));
                    log.len()
                };
                match attempt {
                    1 => {
                        return (StatusCode::TOO_MANY_REQUESTS, [(RETRY_AFTER, "1")])
                            .into_response();
                    }
                    // A slow batch must not block the other slot from finishing
                    // and picking up more work.
                    2 => release.notified().await,
                    4 => release.notify_one(),
                    _ => {}
                }
                let data: Vec<_> = inputs
                    .iter()
                    .enumerate()
                    .map(|(i, text)| {
                        let vector = if text.as_str().unwrap().starts_with("n4") {
                            [1, 0]
                        } else {
                            [0, 1]
                        };
                        json!({"index":i, "embedding":vector})
                    })
                    .collect();
                json!({"data":data}).to_string().into_response()
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let config = format!(
        "search:
  base_url: http://{}
  model: example
  batch_size: 2
  concurrency: 2
  max_rps: 5",
        listener.local_addr()?
    );
    let api = tokio::spawn(async move { axum::serve(listener, app).await });
    let client = Client::configured(&pool, &config).await?;
    let hits = search(&client, json!({"query":"n4","memories":1})).await?;
    assert_eq!(hits["memories"][0]["path"], "n4");
    client.0.cancel().await?;
    api.abort();
    let log = requests.lock().unwrap();
    assert_eq!(log.len(), 6); // Four batches, one retry and one search.
    assert!(log[1].0 - log[0].0 >= Duration::from_millis(950));
    assert!(
        log.windows(2)
            .all(|pair| pair[1].0 - pair[0].0 >= Duration::from_millis(150))
    );
    let mut sizes: Vec<_> = log[1..5].iter().map(|(_, inputs)| inputs.len()).collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [1, 2, 2, 2]);
    Ok(())
}
