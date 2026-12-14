mod index;
mod read;
mod write;

use std::{
    collections::HashSet,
    error::Error,
    fmt,
    sync::{Arc, Mutex},
};

use sqlx::{PgConnection, PgPool};

type MemoryResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Debug)]
pub struct MissingMemory(String);

impl fmt::Display for MissingMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Memory not found: {}", self.0)
    }
}

impl Error for MissingMemory {}

#[derive(Clone)]
pub struct Memory {
    pub pool: PgPool,
    dirty: Option<Arc<Mutex<HashSet<i64>>>>,
}

impl Memory {
    pub async fn connect(database_url: &str, track_changes: bool) -> Result<Self, Box<dyn Error>> {
        let pool = PgPool::connect(database_url).await?;
        sqlx::migrate!().run(&pool).await?;
        Ok(Self {
            pool,
            dirty: track_changes.then(Default::default),
        })
    }

    pub fn mark_dirty(&self, ids: impl IntoIterator<Item = i64>) {
        if let Some(dirty) = &self.dirty {
            dirty.lock().unwrap().extend(ids);
        }
    }

    pub fn take_dirty(&self) -> Vec<i64> {
        self.dirty
            .as_ref()
            .map(|dirty| dirty.lock().unwrap().drain().collect())
            .unwrap_or_default()
    }
}

// The virtual root "/" is only accepted by list_memory.
pub fn node_path(path: &str) -> MemoryResult<&str> {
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
        .ok_or_else(|| MissingMemory(path.to_owned()).into())
}
