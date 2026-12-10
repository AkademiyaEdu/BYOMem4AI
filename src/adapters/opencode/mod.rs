mod conversation;
mod parts;

use std::{env, error::Error};

use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

pub use conversation::ConversationPage;

type ReadResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct OpenCode {
    pool: Option<SqlitePool>,
}

impl OpenCode {
    pub fn from_env() -> Self {
        let pool = env::var_os("OPENCODE_DB_PATH")
            .filter(|path| !path.is_empty())
            .map(|path| {
                let options = SqliteConnectOptions::new().filename(path).read_only(true);
                SqlitePoolOptions::new()
                    .max_connections(1)
                    .idle_timeout(None)
                    .max_lifetime(None)
                    .connect_lazy_with(options)
            });
        Self { pool }
    }
}
