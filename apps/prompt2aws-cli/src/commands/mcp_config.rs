//! `mcp-config` pure read-only MCP client snippet generator (`U11-1`, `C2-5`).
//!
//! Strictly read-only: NEVER writes external client config files, NEVER creates `.prompt2aws`
//! or SQLite databases on disk, and NEVER invokes external subprocesses.

use std::path::{Component, Path, PathBuf};

use clap::{Args, ValueEnum};

use crate::commands::mcp_config_verify::{auto_discover_mcp_binary, build_verify_report};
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
    /// Visual Studio Code (`.vscode/mcp.json`, uses `servers` + `type: "stdio"`)
    #[value(name = "vscode")]
    Vscode,
    /// Claude Code (`.mcp.json`, uses `mcpServers`)
    #[value(name = "claude-code")]
    ClaudeCode,
}

impl McpClientPreset {
    /// Canonical lowercase client identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Windsurf => "windsurf",
            Self::Antigravity => "antigravity",
            Self::Vscode => "vscode",
            Self::ClaudeCode => "claude-code",
        }
    }
}

/// MCP visibility profile matching `prompt2aws-mcp --profile` (`C2-5` / `M2-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum McpProfileArg {
    #[default]
    Full,
    Minimal,
    Reviewer,
    Architect,
    Iac,
}

impl McpProfileArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Minimal => "minimal",
            Self::Reviewer => "reviewer",
            Self::Architect => "architect",
            Self::Iac => "iac",
        }
    }
}

#[derive(Debug, Args)]
pub struct McpConfigArgs {
    /// Target MCP host client (`claude`, `cursor`, `windsurf`, `antigravity`, `vscode`, `claude-code`).
    #[arg(long, value_enum)]
    pub client: McpClientPreset,
    /// Include `--read-only` in generated `prompt2aws-mcp` arguments.
    #[arg(long)]
    pub read_only: bool,
    /// Include `--toolsets <SPEC>` (`all` or comma-separated subset: core,workbench,eca,ai,lifecycle).
    #[arg(long, value_name = "SPEC")]
    pub toolsets: Option<String>,
    /// MCP tool visibility profile (`full`, `minimal`, `reviewer`, `architect`, `iac`; defaults to `full`).
    #[arg(long, value_enum)]
    pub profile: Option<McpProfileArg>,
    /// Binary path override (`auto` to probe adjacent/PATH `prompt2aws-mcp`, or explicit path).
    #[arg(long, value_name = "AUTO_OR_PATH")]
    pub binary_path: Option<String>,
    /// Perform read-only filesystem metadata and containment checks (`filesystem_check_only`, zero subprocesses).
    #[arg(long)]
    pub verify: bool,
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

fn resolve_binary_command(binary_path: Option<&str>, cwd: &Path) -> Result<String, CliFailure> {
    let Some(raw) = binary_path else {
        return Ok("prompt2aws-mcp".to_string());
    };
    let trimmed = raw.trim();
    validate_path_chars(trimmed, "--binary-path")?;
    if trimmed.eq_ignore_ascii_case("auto") {
        return Ok(auto_discover_mcp_binary().unwrap_or_else(|| "prompt2aws-mcp".to_string()));
    }
    let p = Path::new(trimmed);
    if p.is_absolute()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.starts_with('.')
    {
        let resolved = resolve_path(cwd, p.to_path_buf(), "--binary-path")?;
        return Ok(resolved.to_string_lossy().into_owned());
    }
    Ok(trimmed.to_string())
}

struct ResolvedMcpPaths {
    workspace_dir: PathBuf,
    db_path: PathBuf,
    catalog_dir: Option<PathBuf>,
}

fn resolve_mcp_paths(global: &GlobalCliArgs, cwd: &Path) -> Result<ResolvedMcpPaths, CliFailure> {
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
    Ok(ResolvedMcpPaths {
        workspace_dir,
        db_path,
        catalog_dir,
    })
}

/// Builds the ready-to-paste client JSON payload for `prompt2aws-mcp` without writing files.
pub fn build_mcp_config_json(
    client: McpClientPreset,
    global: &GlobalCliArgs,
    read_only: bool,
    toolsets: Option<&str>,
    profile: Option<McpProfileArg>,
    binary_path: Option<&str>,
    cwd: &Path,
) -> Result<serde_json::Value, CliFailure> {
    let paths = resolve_mcp_paths(global, cwd)?;
    let command = resolve_binary_command(binary_path, cwd)?;
    let mut mcp_args = vec![
        "--workspace".to_string(),
        paths.workspace_dir.to_string_lossy().into_owned(),
        "--db".to_string(),
        paths.db_path.to_string_lossy().into_owned(),
    ];
    if let Some(cat) = paths.catalog_dir {
        mcp_args.push("--catalog".to_string());
        mcp_args.push(cat.to_string_lossy().into_owned());
    }
    if read_only {
        mcp_args.push("--read-only".to_string());
    }
    if let Some(prof) = profile {
        mcp_args.push("--profile".to_string());
        mcp_args.push(prof.as_str().to_string());
    }
    if let Some(raw_spec) = toolsets {
        let normalized = normalize_toolsets_spec(raw_spec)?;
        mcp_args.push("--toolsets".to_string());
        mcp_args.push(normalized);
    }

    Ok(match client {
        McpClientPreset::Vscode => serde_json::json!({
            "servers": {
                "prompt2aws": {
                    "type": "stdio",
                    "command": command,
                    "args": mcp_args
                }
            }
        }),
        McpClientPreset::Claude
        | McpClientPreset::Cursor
        | McpClientPreset::Windsurf
        | McpClientPreset::Antigravity
        | McpClientPreset::ClaudeCode => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "command": command,
                    "args": mcp_args
                }
            }
        }),
    })
}

pub fn run_mcp_config(args: McpConfigArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let payload = build_mcp_config_json(
        args.client,
        global,
        args.read_only,
        args.toolsets.as_deref(),
        args.profile,
        args.binary_path.as_deref(),
        &cwd,
    )?;

    if args.verify {
        let paths = resolve_mcp_paths(global, &cwd)?;
        let command = resolve_binary_command(args.binary_path.as_deref(), &cwd)?;
        let (ok, report) = build_verify_report(
            args.client.as_str(),
            &command,
            &paths.workspace_dir,
            &paths.db_path,
            paths.catalog_dir.as_ref(),
            &cwd,
            payload,
        )?;
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(format!("failed serializing verify JSON: {err}")))?;
        println!("{pretty}");
        if !ok {
            return Err(CliFailure::validation(
                "mcp-config --verify detected invalid binary or workspace/catalog path metadata",
            ));
        }
        return Ok(());
    }

    let pretty = serde_json::to_string_pretty(&payload)
        .map_err(|err| CliFailure::runtime(format!("failed serializing MCP config JSON: {err}")))?;
    println!("{pretty}");
    Ok(())
}

#[cfg(test)]
#[path = "mcp_config_test.rs"]
mod tests;
