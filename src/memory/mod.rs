mod index;
mod patch;
mod read;
mod write;

use std::{
    collections::HashSet,
    error::Error,
    fmt,
    io::ErrorKind,
    sync::{Arc, Mutex},
    time::Duration,
};

use sqlx::{PgConnection, PgPool, migrate::MigrateError};
use tokio::time::sleep;

use crate::config::MemoryConfig;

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
    pub retry_interval: Duration,
    dirty: Option<Arc<Mutex<HashSet<i64>>>>,
}

pub fn is_connection_error(error: &sqlx::Error) -> bool {
    match error {
        sqlx::Error::PoolTimedOut => true,
        sqlx::Error::Io(err) => matches!(
            err.kind(),
            ErrorKind::NotFound // PostgreSQL hasn't created its Unix socket yet.
                | ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::NotConnected
                | ErrorKind::BrokenPipe
                | ErrorKind::UnexpectedEof
                | ErrorKind::TimedOut
                | ErrorKind::HostUnreachable
                | ErrorKind::NetworkUnreachable
                | ErrorKind::NetworkDown
        ),
        sqlx::Error::Database(err) => matches!(
            err.code().as_deref(),
            Some("08000" | "08001" | "08003" | "08006") // Connection lost or unavailable.
                | Some("53300") // Too many connections.
                | Some("57P01" | "57P02" | "57P03" | "57P05") // Shutdown, startup or idle timeout.
        ),
        _ => false,
    }
}

impl Memory {
    pub async fn connect(
        config: MemoryConfig,
        track_changes: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let retry_ms = config.retry_interval_ms.map_or(5000, |n| n.get());
        let retry_interval = Duration::from_millis(retry_ms);
        // The migrator acquires the first connection, so the same retry covers both steps.
        let pool = PgPool::connect_lazy(&config.database_url)?;
        while let Err(error) = sqlx::migrate!().run(&pool).await {
            match &error {
                MigrateError::Execute(err) | MigrateError::ExecuteMigration(err, _)
                    if is_connection_error(err) => {}
                _ => return Err(error.into()),
            }
            eprintln!("PostgreSQL connection failed: {error}; retrying in {retry_ms} ms");
            sleep(retry_interval).await;
        }
        Ok(Self {
            pool,
            retry_interval,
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
