//! `mcp-config` pure read-only MCP client snippet generator (`U11-1`).
//!
//! Strictly read-only: NEVER writes external client config files, NEVER creates `.prompt2aws`
//! or SQLite databases on disk, and NEVER invokes external processes.

use std::path::{Component, Path, PathBuf};

use clap::{Args, ValueEnum};

use crate::commands::{CliFailure, GlobalCliArgs};

/// Supported MCP host clients for ready-to-paste JSON snippet generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum McpClientPreset {
    /// Claude Desktop (`claude_desktop_config.json`)
    Claude,
    /// Cursor (`.cursor/mcp.json` or `~/.cursor/mcp.json`)
    Cursor,
    /// Windsurf (`~/.codeium/windsurf/mcp_config.json`)
    Windsurf,
    /// Antigravity (`~/.gemini/antigravity/mcp_config.json`)
    Antigravity,
}

impl McpClientPreset {
    /// Canonical lowercase client identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Windsurf => "windsurf",
            Self::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Args)]
pub struct McpConfigArgs {
    /// Target MCP host client (`claude`, `cursor`, `windsurf`, `antigravity`).
    #[arg(long, value_enum)]
    pub client: McpClientPreset,
    /// Include `--read-only` in generated `prompt2aws-mcp` arguments.
    #[arg(long)]
    pub read_only: bool,
    /// Include `--toolsets <SPEC>` (`all` or comma-separated subset: core,workbench,eca,ai,lifecycle).
    #[arg(long, value_name = "SPEC")]
    pub toolsets: Option<String>,
}

fn non_empty_env_path(name: &str) -> Result<Option<PathBuf>, CliFailure> {
    let Ok(val) = std::env::var(name) else {
        return Ok(None);
    };
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    validate_path_chars(trimmed, name)?;
    Ok(Some(PathBuf::from(trimmed)))
}

fn validate_path_chars(raw: &str, label: &str) -> Result<(), CliFailure> {
    if raw.trim().is_empty() {
        return Err(CliFailure::validation(format!(
            "{label} path must not be empty"
        )));
    }
    if raw.chars().any(|c| c.is_control()) {
        return Err(CliFailure::validation(format!(
            "{label} path must not contain control characters"
        )));
    }
    Ok(())
}

/// Lexically normalizes `.` and `..` components on an absolute path without touching disk
/// or introducing Windows `\\?\` verbatim prefixes.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_path(cwd: &Path, raw: PathBuf, label: &str) -> Result<PathBuf, CliFailure> {
    let raw_str = raw.to_string_lossy();
    validate_path_chars(&raw_str, label)?;
    let joined = if raw.is_absolute() {
        raw
    } else {
        cwd.join(raw)
    };
    Ok(normalize_lexical(&joined))
}

fn normalize_toolsets_spec(spec: &str) -> Result<String, CliFailure> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(CliFailure::validation(
            "--toolsets must not be empty; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle",
        ));
    }
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok("all".to_string());
    }
    let mut tokens = Vec::new();
    for part in trimmed.split(',') {
        let tok = part.trim().to_ascii_lowercase();
        if tok.is_empty() {
            return Err(CliFailure::validation(
                "empty entry in --toolsets list; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle",
            ));
        }
        match tok.as_str() {
            "all" => return Ok("all".to_string()),
            "core" | "workbench" | "eca" | "ai" | "lifecycle" => {
                if !tokens.contains(&tok) {
                    tokens.push(tok);
                }
            }
            other => {
                return Err(CliFailure::validation(format!(
                    "unknown toolset '{other}'; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle"
                )));
            }
        }
    }
    Ok(tokens.join(","))
}

/// Builds the ready-to-paste `mcpServers` JSON payload for `prompt2aws-mcp` without writing files.
pub fn build_mcp_config_json(
    client: McpClientPreset,
    global: &GlobalCliArgs,
    read_only: bool,
    toolsets: Option<&str>,
    cwd: &Path,
) -> Result<serde_json::Value, CliFailure> {
    let workspace_dir = match &global.workspace {
        Some(ws) => resolve_path(cwd, ws.clone(), "--workspace")?,
        None => match non_empty_env_path("P2A_WORKSPACE_DIR")? {
            Some(ws) => resolve_path(cwd, ws, "P2A_WORKSPACE_DIR")?,
            None => normalize_lexical(cwd),
        },
    };

    let db_path = match &global.db {
        Some(db) => resolve_path(cwd, db.clone(), "--db")?,
        None => match non_empty_env_path("P2A_DB_PATH")? {
            Some(db) => resolve_path(cwd, db, "P2A_DB_PATH")?,
            None => workspace_dir.join(".prompt2aws").join("prompt2aws.sqlite"),
        },
    };

    let catalog_dir = match &global.catalog {
        Some(cat) => Some(resolve_path(cwd, cat.clone(), "--catalog")?),
        None => match non_empty_env_path("P2A_CATALOG_DIR")? {
            Some(cat) => Some(resolve_path(cwd, cat, "P2A_CATALOG_DIR")?),
            None => None,
        },
    };

    let mut mcp_args = vec![
        "--workspace".to_string(),
        workspace_dir.to_string_lossy().into_owned(),
        "--db".to_string(),
        db_path.to_string_lossy().into_owned(),
    ];
    if let Some(cat) = catalog_dir {
        mcp_args.push("--catalog".to_string());
        mcp_args.push(cat.to_string_lossy().into_owned());
    }
    if read_only {
        mcp_args.push("--read-only".to_string());
    }
    if let Some(raw_spec) = toolsets {
        let normalized = normalize_toolsets_spec(raw_spec)?;
        mcp_args.push("--toolsets".to_string());
        mcp_args.push(normalized);
    }

    let _client_id = client.as_str();
    Ok(serde_json::json!({
        "mcpServers": {
            "prompt2aws": {
                "command": "prompt2aws-mcp",
                "args": mcp_args
            }
        }
    }))
}

pub fn run_mcp_config(args: McpConfigArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let payload = build_mcp_config_json(
        args.client,
        global,
        args.read_only,
        args.toolsets.as_deref(),
        &cwd,
    )?;
    let pretty = serde_json::to_string_pretty(&payload)
        .map_err(|err| CliFailure::runtime(format!("failed serializing MCP config JSON: {err}")))?;
    println!("{pretty}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_json_for_all_four_clients() {
        let global = GlobalCliArgs {
            workspace: Some(PathBuf::from("./demo-ws")),
            db: None,
            catalog: None,
            quiet: false,
        };
        let cwd = Path::new("/tmp/repo");
        for client in [
            McpClientPreset::Claude,
            McpClientPreset::Cursor,
            McpClientPreset::Windsurf,
            McpClientPreset::Antigravity,
        ] {
            let val = build_mcp_config_json(client, &global, false, None, cwd)
                .ok()
                .unwrap_or_else(|| unreachable!());
            let srv = &val["mcpServers"]["prompt2aws"];
            assert_eq!(srv["command"], "prompt2aws-mcp");
            let args = srv["args"].as_array().unwrap_or_else(|| unreachable!());
            assert_eq!(args[0], "--workspace");
            assert_eq!(args[2], "--db");
            let db_str = args[3].as_str().unwrap_or_default();
            assert!(db_str.ends_with("prompt2aws.sqlite"));
        }
    }

    #[test]
    fn rejects_invalid_toolset_name() {
        let global = GlobalCliArgs::default();
        let err = build_mcp_config_json(
            McpClientPreset::Cursor,
            &global,
            true,
            Some("core,bogus"),
            Path::new("/tmp/repo"),
        )
        .err()
        .unwrap_or_else(|| unreachable!());
        assert_eq!(err.code, 1);
        assert!(err.message.contains("unknown toolset"));
    }
}
