use std::{
    env,
    error::Error,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
};

use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub opencode_db_path: Option<PathBuf>,
    pub http: Option<HttpConfig>,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpConfig {
    pub listen: SocketAddr,
    pub allowed_hosts: Vec<String>,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 8765)),
            allowed_hosts: Vec::new(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Option<Self>, Box<dyn Error>> {
        let mut args = env::args_os().skip(1);
        let mut config = match args.next().as_deref() {
            None => Self::default(),
            Some(flag) if flag == "-h" || flag == "--help" => {
                println!("Usage: byomem4ai [--config <path>]");
                return Ok(None);
            }
            Some(flag) if flag == "--config" => {
                let path = args.next().ok_or("Expected a path after --config")?;
                if args.next().is_some() {
                    return Err("Usage: byomem4ai [--config <path>]".into());
                }
                Self::read(Path::new(&path))?
            }
            Some(_) => return Err("Usage: byomem4ai [--config <path>]".into()),
        };

        if config.opencode_db_path.is_none() {
            config.opencode_db_path = env::var_os("OPENCODE_DB_PATH")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from);
        }
        Ok(Some(config))
    }

    fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("Cannot read config {}: {error}", path.display()))?;
        let mut config = serde_yaml_ng::from_str::<Option<Self>>(&text)
            .map_err(|error| format!("Invalid config {}: {error}", path.display()))?
            .unwrap_or_default();

        if let Some(db_path) = &mut config.opencode_db_path {
            if db_path.as_os_str().is_empty() {
                return Err(format!("opencode_db_path is empty in {}", path.display()).into());
            }
            if db_path.is_relative() {
                let directory = path.parent().unwrap_or_else(|| Path::new("."));
                *db_path = directory.join(&db_path);
            }
        }
        Ok(config)
    }
}
