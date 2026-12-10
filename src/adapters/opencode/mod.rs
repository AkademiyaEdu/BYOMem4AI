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
    pool: Option<SqlitePool>,
}

impl OpenCode {
    pub fn new(db_path: Option<PathBuf>) -> Self {
        let pool = db_path.map(|path| {
            let options = SqliteConnectOptions::new().filename(path).read_only(true);
            SqlitePoolOptions::new()
                .max_connections(1)
                .idle_timeout(None)
                .max_lifetime(None)
                .connect_lazy_with(options)
        });
        Self { pool }
    }

    async fn begin_read(&self) -> ReadResult<Transaction<'static, Sqlite>> {
        let pool = self
            .pool
            .as_ref()
            .ok_or("Set opencode_db_path in the YAML config or OPENCODE_DB_PATH")?;
        let db = pool.begin().await.map_err(|error| {
            let options = pool.connect_options();
            format!(
                "Cannot start OpenCode read at {}: {error}",
                options.get_filename().display()
            )
        })?;
        Ok(db)
    }
}
