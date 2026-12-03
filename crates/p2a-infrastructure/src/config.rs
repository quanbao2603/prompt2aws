//! Local-first configuration defaults (`AGENTS.md` §15.1: default bind strictly `127.0.0.1`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const DEFAULT_BIND_HOST: &str = "127.0.0.1";
pub const DEFAULT_SERVER_PORT: u16 = 47831;
pub const DEFAULT_MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct P2aConfig {
    pub bind_host: String,
    pub port: u16,
    pub workspace_dir: PathBuf,
    pub db_path: PathBuf,
    pub catalog_dir: Option<PathBuf>,
    pub max_body_bytes: usize,
}

impl Default for P2aConfig {
    fn default() -> Self {
        let workspace_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let db_path = workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite");
        Self {
            bind_host: DEFAULT_BIND_HOST.to_string(),
            port: DEFAULT_SERVER_PORT,
            workspace_dir,
            db_path,
            catalog_dir: None,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
        }
    }
}

impl P2aConfig {
    /// Applies safe environment variable overrides (`P2A_WORKSPACE_DIR`, `P2A_DB_PATH`, `P2A_CATALOG_DIR`).
    /// Never enables `0.0.0.0` binding automatically.
    pub fn with_env_overrides(mut self) -> Self {
        if let Ok(ws) = std::env::var("P2A_WORKSPACE_DIR") {
            if !ws.trim().is_empty() {
                self.workspace_dir = PathBuf::from(ws);
            }
        }
        if let Ok(db) = std::env::var("P2A_DB_PATH") {
            if !db.trim().is_empty() {
                self.db_path = PathBuf::from(db);
            }
        }
        if let Ok(cat) = std::env::var("P2A_CATALOG_DIR") {
            if !cat.trim().is_empty() {
                self.catalog_dir = Some(PathBuf::from(cat));
            }
        }
        self
    }
}
