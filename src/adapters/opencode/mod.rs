mod conversation;

use std::{env, error::Error, path::PathBuf, sync::Arc};

use rusqlite::{Connection, OpenFlags};
use tokio::sync::Mutex;

pub use conversation::ConversationPage;

type ReadResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct OpenCode {
    db_path: Option<PathBuf>,
    connection: Arc<Mutex<Option<Connection>>>,
}

impl OpenCode {
    pub fn from_env() -> Self {
        let db_path = env::var_os("OPENCODE_DB_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Self {
            db_path,
            connection: Arc::new(Mutex::new(None)),
        }
    }

    async fn with_connection<T: Send + 'static>(
        &self,
        read: impl FnOnce(&mut Connection) -> ReadResult<T> + Send + 'static,
    ) -> ReadResult<T> {
        let path = self
            .db_path
            .clone()
            .ok_or("Set OPENCODE_DB_PATH to the OpenCode SQLite database path")?;

        // Wait for the shared connection before occupying a blocking thread.
        let mut connection = self.connection.clone().lock_owned().await;
        tokio::task::spawn_blocking(move || {
            let db = match &mut *connection {
                Some(db) => db,
                vacant @ None => {
                    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                        .map_err(|error| {
                        format!(
                            "Cannot open OpenCode database at {}: {error}",
                            path.display()
                        )
                    })?;
                    vacant.insert(db)
                }
            };
            read(db)
        })
        .await?
    }
}
