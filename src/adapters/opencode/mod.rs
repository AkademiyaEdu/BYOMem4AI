mod attachment;
mod conversation;
mod index;
mod list;
mod messages;
mod parts;
mod turn;

use std::{collections::HashSet, error::Error, path::PathBuf};

use sqlx::{
    Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

type ReadResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct OpenCode {
    source: String,
    pool: SqlitePool,
    blobs_dir: PathBuf,
    exclude_agents: HashSet<String>,
}

impl OpenCode {
    pub fn new(
        source: String,
        db_path: PathBuf,
        blobs_dir: Option<PathBuf>,
        exclude_agents: HashSet<String>,
    ) -> Self {
        let blobs_dir = blobs_dir.unwrap_or_else(|| db_path.with_file_name("blobs"));
        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .read_only(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_lazy_with(options);
        Self {
            source,
            pool,
            blobs_dir,
            exclude_agents,
        }
    }

    async fn begin_read(&self) -> ReadResult<Transaction<'static, Sqlite>> {
        let db = self.pool.begin().await.map_err(|error| {
            let options = self.pool.connect_options();
            format!(
                "Cannot start OpenCode read at {}: {error}",
                options.get_filename().display()
            )
        })?;
        Ok(db)
    }
}
