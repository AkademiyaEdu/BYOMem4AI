mod conversation;
mod messages;
mod parts;
mod turn;

use std::{error::Error, path::PathBuf};

use sqlx::{
    Sqlite, SqlitePool, Transaction,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

pub use conversation::ConversationPage;
pub use turn::ConversationTurn;

type ReadResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct OpenCode {
    source: String,
    pool: SqlitePool,
}

impl OpenCode {
    pub fn new(source: String, db_path: PathBuf) -> Self {
        let options = SqliteConnectOptions::new()
            .filename(db_path)
            .read_only(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_lazy_with(options);
        Self { source, pool }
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
