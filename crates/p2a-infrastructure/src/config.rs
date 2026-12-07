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
        self.apply_env_overrides_with(|key| std::env::var(key).ok());
        self
    }

    fn apply_env_overrides_with<F>(&mut self, lookup: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut workspace_overridden = false;
        if let Some(ws) = lookup("P2A_WORKSPACE_DIR") {
            if !ws.trim().is_empty() {
                self.workspace_dir = PathBuf::from(ws);
                workspace_overridden = true;
            }
        }
        let explicit_db = lookup("P2A_DB_PATH")
            .map(|db| db.trim().to_string())
            .filter(|db| !db.is_empty());
        if let Some(db) = explicit_db {
            self.db_path = PathBuf::from(db);
        } else if workspace_overridden {
            self.db_path = self
                .workspace_dir
                .join(".prompt2aws")
                .join("prompt2aws.sqlite");
        }
        if let Some(cat) = lookup("P2A_CATALOG_DIR") {
            if !cat.trim().is_empty() {
                self.catalog_dir = Some(PathBuf::from(cat));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_env_overrides_recomputes_db_path_when_only_workspace_dir_is_set() {
        let mut cfg = P2aConfig::default();
        cfg.apply_env_overrides_with(|k| match k {
            "P2A_WORKSPACE_DIR" => Some("/tmp/custom_ws".to_string()),
            _ => None,
        });
        assert_eq!(cfg.workspace_dir, PathBuf::from("/tmp/custom_ws"));
        assert_eq!(
            cfg.db_path,
            PathBuf::from("/tmp/custom_ws")
                .join(".prompt2aws")
                .join("prompt2aws.sqlite")
        );

        let mut cfg2 = P2aConfig::default();
        cfg2.apply_env_overrides_with(|k| match k {
            "P2A_WORKSPACE_DIR" => Some("/tmp/custom_ws".to_string()),
            "P2A_DB_PATH" => Some("/tmp/explicit.sqlite".to_string()),
            _ => None,
        });
        assert_eq!(cfg2.workspace_dir, PathBuf::from("/tmp/custom_ws"));
        assert_eq!(cfg2.db_path, PathBuf::from("/tmp/explicit.sqlite"));
    }
}
