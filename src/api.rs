use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Request, State, rejection::JsonRejection},
    http::{StatusCode, header, uri::Authority},
    middleware::{self, Next},
    response::Response,
    routing::post,
};
use serde_json::{Value, json};

use crate::{
    memory::MissingMemory,
    server::McpServer,
    types::{
        memory::{Catalogs, ListMemoryArgs, Memories, ReadMemoryArgs},
        search::IndexJobArgs,
    },
};

type ApiError = (StatusCode, Json<Value>);

fn error(status: StatusCode, message: impl ToString) -> ApiError {
    (status, Json(json!({ "error": message.to_string() })))
}

fn json_error(err: JsonRejection) -> ApiError {
    error(err.status(), err.body_text())
}

fn memory_error(err: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    if err.is::<sqlx::Error>() {
        eprintln!("Memory query failed: {err}");
        error(StatusCode::INTERNAL_SERVER_ERROR, "Memory query failed")
    } else if err.is::<MissingMemory>() {
        error(StatusCode::NOT_FOUND, err)
    } else {
        error(StatusCode::BAD_REQUEST, err)
    }
}

pub fn router(server: McpServer, allowed_hosts: Vec<String>) -> Router {
    Router::new()
        .route("/api/memories/read", post(memories))
        .route("/api/catalog", post(catalog))
        .route("/api/index-jobs", post(index_job))
        .with_state(server)
        .layer(middleware::from_fn_with_state(
            Arc::new(allowed_hosts),
            check_host,
        ))
}

// These routes don't go through rmcp's Host validation, including in local
// debugging mode where loopback requests can be unauthenticated.
async fn check_host(
    State(allowed): State<Arc<Vec<String>>>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<Authority>().ok());
    let Some(host) = host.filter(|h| {
        allowed.iter().any(|a| {
            a.eq_ignore_ascii_case(h.as_str())
                || a.eq_ignore_ascii_case(h.host().trim_matches(['[', ']']))
        })
    }) else {
        return Err(error(StatusCode::FORBIDDEN, "Host is not allowed"));
    };
    if let Some(origin) = request.headers().get(header::ORIGIN) {
        let origin = origin
            .to_str()
            .ok()
            .and_then(|s| s.parse::<axum::http::Uri>().ok());
        if origin.as_ref().and_then(|uri| uri.authority()) != Some(&host) {
            return Err(error(StatusCode::FORBIDDEN, "Origin is not allowed"));
        }
    }
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    Ok(response)
}

async fn memories(
    State(server): State<McpServer>,
    body: Result<Json<ReadMemoryArgs>, JsonRejection>,
) -> Result<Json<Memories>, ApiError> {
    let Json(args) = body.map_err(json_error)?;
    let memory = server
        .memory()
        .map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, e))?;
    memory
        .read(&args.paths)
        .await
        .map(Json)
        .map_err(memory_error)
}

async fn catalog(
    State(server): State<McpServer>,
    body: Result<Json<ListMemoryArgs>, JsonRejection>,
) -> Result<Json<Catalogs>, ApiError> {
    let Json(args) = body.map_err(json_error)?;
    let memory = server
        .memory()
        .map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, e))?;
    memory
        .list(&args.queries)
        .await
        .map(Json)
        .map_err(memory_error)
}

async fn index_job(
    State(server): State<McpServer>,
    body: Result<Json<IndexJobArgs>, JsonRejection>,
) -> Result<StatusCode, ApiError> {
    let Json(IndexJobArgs { source, session_id }) = body.map_err(json_error)?;
    if source.trim().is_empty() || session_id.trim().is_empty() || session_id.contains('\0') {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Invalid source or session ID",
        ));
    }
    server
        .source(&source)
        .map_err(|e| error(StatusCode::NOT_FOUND, e))?;
    let search = server
        .search
        .as_ref()
        .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Search is disabled"))?;
    search
        .enqueue(source, session_id)
        .map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, e))?;
    Ok(StatusCode::ACCEPTED)
}
