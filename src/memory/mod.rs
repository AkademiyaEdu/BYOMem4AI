mod read;
#[cfg(test)]
mod tests;
mod write;

use std::error::Error;

use rmcp::schemars;
use sqlx::{PgConnection, PgPool};

pub use read::Memories;

pub fn nullable_string(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({ "anyOf": [{ "type": "string" }, { "type": "null" }] })
}

type MemoryResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct Memory {
    pool: PgPool,
}

impl Memory {
    pub async fn connect(database_url: &str) -> Result<Self, Box<dyn Error>> {
        let pool = PgPool::connect(database_url).await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self { pool })
    }
}

// The virtual root "/" is only accepted by list_memory.
fn node_path(path: &str) -> MemoryResult<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    for name in path.split('/') {
        if name.trim().is_empty()
            || name.contains('\0')
            || (name.starts_with('[') && name.ends_with(']'))
            || (name.starts_with("__") && name.ends_with("__"))
        {
            return Err(
                format!("Invalid or reserved memory name {name:?} in path {path:?}").into(),
            );
        }
    }
    Ok(path)
}

async fn resolve(db: &mut PgConnection, path: &str) -> MemoryResult<i64> {
    sqlx::query_scalar::<_, Option<i64>>("SELECT memory_id($1)")
        .bind(path)
        .fetch_one(db)
        .await?
        .ok_or_else(|| format!("Memory not found: {path}").into())
}
