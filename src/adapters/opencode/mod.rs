mod conversation;

use std::{env, path::PathBuf};

pub use conversation::ConversationPage;

#[derive(Clone)]
pub struct OpenCode {
    db_path: Option<PathBuf>,
}

impl OpenCode {
    pub fn from_env() -> Self {
        let db_path = env::var_os("OPENCODE_DB_PATH")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        Self { db_path }
    }
}
