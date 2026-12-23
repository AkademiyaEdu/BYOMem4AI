use std::{
    collections::{BTreeMap, HashSet},
    env,
    error::Error,
    fs,
    net::{Ipv4Addr, SocketAddr},
    num::{NonZeroU16, NonZeroU64},
    path::{Path, PathBuf},
};

use serde::Deserialize;

use crate::types::search::SearchFilters;

const USAGE: &str = "Usage: byomem4ai [--config <path>]\n       byomem4ai generate-token";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub sources: BTreeMap<String, SourceConfig>,
    pub memory: Option<MemoryConfig>,
    pub search: Option<SearchConfig>,
    pub http: Option<HttpConfig>,
    #[serde(default)]
    pub mcp: McpConfig,
    #[serde(default)]
    pub tokens: BTreeMap<String, TokenConfig>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpConfig {
    pub instructions: Vec<String>,
    pub exclude_tools: HashSet<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenConfig {
    pub hash: String,
    pub instructions: Option<Vec<String>>,
    pub exclude_tools: Option<HashSet<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    #[serde(default)]
    pub default_exclude: SearchFilters,
    pub batch_size: Option<NonZeroU16>,
    pub concurrency: Option<NonZeroU16>,
    // Explicit null disables pacing for local providers.
    #[serde(default = "default_max_rps")]
    pub max_rps: Option<NonZeroU16>,
}

fn default_max_rps() -> Option<NonZeroU16> {
    NonZeroU16::new(10)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryConfig {
    pub database_url: String,
    pub retry_interval_ms: Option<NonZeroU64>,
}

#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum SourceConfig {
    #[serde(rename = "opencode")]
    OpenCode {
        db_path: PathBuf,
        blobs_dir: Option<PathBuf>,
        #[serde(default)]
        exclude_agents: HashSet<String>,
    },
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpConfig {
    pub listen: Vec<SocketAddr>,
    pub allowed_hosts: Vec<String>,
    pub auth: AuthConfig,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    pub disabled: bool,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            listen: vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 8765))],
            allowed_hosts: Vec::new(),
            auth: AuthConfig::default(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Option<Self>, Box<dyn Error>> {
        let mut args = env::args_os().skip(1);
        let mut config = match args.next().as_deref() {
            None => Self::default(),
            Some(flag) if flag == "-h" || flag == "--help" => {
                println!("{USAGE}");
                return Ok(None);
            }
            Some(cmd) if cmd == "generate-token" && args.next().is_none() => {
                crate::auth::generate_token()?;
                return Ok(None);
            }
            Some(flag) if flag == "--config" => {
                let path = args.next().ok_or("Expected a path after --config")?;
                if args.next().is_some() {
                    return Err(USAGE.into());
                }
                Self::read(Path::new(&path))?
            }
            Some(_) => return Err(USAGE.into()),
        };

        if config.sources.is_empty()
            && let Some(path) = env::var_os("OPENCODE_DB_PATH").filter(|path| !path.is_empty())
        {
            config.sources.insert(
                "opencode-main".into(),
                SourceConfig::OpenCode {
                    db_path: PathBuf::from(path),
                    blobs_dir: None,
                    exclude_agents: HashSet::new(),
                },
            );
        }
        Ok(Some(config))
    }

    fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("Cannot read config {}: {error}", path.display()))?;
        // A YAML mapping rejects duplicate keys before deserializing into the source map.
        let mut config = serde_yaml_ng::from_str(&text)
            .and_then(serde_yaml_ng::from_value::<Option<Self>>)
            .map_err(|error| format!("Invalid config {}: {error}", path.display()))?
            .unwrap_or_default();

        let directory = path.parent().unwrap_or_else(|| Path::new("."));
        for (name, source) in &mut config.sources {
            if name.trim().is_empty() {
                return Err(format!("Source name is empty in {}", path.display()).into());
            }
            let SourceConfig::OpenCode {
                db_path, blobs_dir, ..
            } = source;
            for (key, value) in [
                ("db_path", Some(db_path)),
                ("blobs_dir", blobs_dir.as_mut()),
            ] {
                let Some(value) = value else { continue };
                if value.as_os_str().is_empty() {
                    return Err(format!(
                        "{key} for source {name:?} is empty in {}",
                        path.display()
                    )
                    .into());
                }
                if value.is_relative() {
                    *value = directory.join(&value);
                }
            }
        }
        Ok(config)
    }
}
