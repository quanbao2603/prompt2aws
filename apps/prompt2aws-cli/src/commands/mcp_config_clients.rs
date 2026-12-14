//! Client preset formatting, OS-aware config path hints, and Streamable HTTP env-ref
//! contracts for `prompt2aws mcp-config` (`U11-1`, `C2-5`, `C-P1-1`).

use std::collections::BTreeSet;
use std::path::Path;

use clap::ValueEnum;
use p2a_application::{EffectiveMcpPolicy, KNOWN_MCP_TOOLSETS};

use crate::commands::CliFailure;

/// Supported MCP host clients for ready-to-paste config snippet generation (`C-P1-1`).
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
    /// Visual Studio Code (`.vscode/mcp.json`)
    #[value(name = "vscode")]
    Vscode,
    /// Claude Code (`.mcp.json` or `~/.claude.json`)
    #[value(name = "claude-code")]
    ClaudeCode,
    /// Cline (`cline_mcp_settings.json`)
    Cline,
    /// Zed (`settings.json` `context_servers`)
    Zed,
    /// OpenAI Codex CLI (`~/.codex/mcp.json`)
    Codex,
    /// Google Gemini CLI (`~/.gemini/settings.json`)
    #[value(name = "gemini-cli")]
    GeminiCli,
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
            Self::Cline => "cline",
            Self::Zed => "zed",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini-cli",
        }
    }

    /// OS-aware target configuration file hint printed to `stderr` when `!quiet` (`C-P1-1`).
    pub const fn target_config_path_hint(self) -> &'static str {
        #[cfg(windows)]
        {
            match self {
                Self::Claude => r"%APPDATA%\Claude\claude_desktop_config.json",
                Self::Cursor => r".cursor\mcp.json (or %USERPROFILE%\.cursor\mcp.json)",
                Self::Windsurf => r"%USERPROFILE%\.codeium\windsurf\mcp_config.json",
                Self::Antigravity => r"%USERPROFILE%\.gemini\antigravity\mcp_config.json",
                Self::Vscode => r".vscode\mcp.json",
                Self::ClaudeCode => r".mcp.json (or %USERPROFILE%\.claude.json)",
                Self::Cline => r"VS Code Cline cline_mcp_settings.json",
                Self::Zed => r"%APPDATA%\Zed\settings.json",
                Self::Codex => r"%USERPROFILE%\.codex\mcp.json",
                Self::GeminiCli => {
                    r".gemini\settings.json (or %USERPROFILE%\.gemini\settings.json)"
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::Claude => "~/Library/Application Support/Claude/claude_desktop_config.json",
                Self::Cursor => ".cursor/mcp.json (or ~/.cursor/mcp.json)",
                Self::Windsurf => "~/.codeium/windsurf/mcp_config.json",
                Self::Antigravity => "~/.gemini/antigravity/mcp_config.json",
                Self::Vscode => ".vscode/mcp.json",
                Self::ClaudeCode => ".mcp.json (or ~/.claude.json)",
                Self::Cline => "VS Code Cline cline_mcp_settings.json",
                Self::Zed => "~/.config/zed/settings.json",
                Self::Codex => "~/.codex/mcp.json",
                Self::GeminiCli => ".gemini/settings.json (or ~/.gemini/settings.json)",
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            match self {
                Self::Claude => "~/.config/Claude/claude_desktop_config.json",
                Self::Cursor => ".cursor/mcp.json (or ~/.cursor/mcp.json)",
                Self::Windsurf => "~/.codeium/windsurf/mcp_config.json",
                Self::Antigravity => "~/.gemini/antigravity/mcp_config.json",
                Self::Vscode => ".vscode/mcp.json",
                Self::ClaudeCode => ".mcp.json (or ~/.claude.json)",
                Self::Cline => "VS Code Cline cline_mcp_settings.json",
                Self::Zed => "~/.config/zed/settings.json",
                Self::Codex => "~/.codex/mcp.json",
                Self::GeminiCli => ".gemini/settings.json (or ~/.gemini/settings.json)",
            }
        }
    }

    /// Documented env-var interpolation syntax for Streamable HTTP `P2A_MCP_HTTP_TOKEN`, if supported.
    pub const fn http_env_token_syntax(self) -> Option<&'static str> {
        match self {
            Self::Vscode | Self::Cursor => Some("${env:P2A_MCP_HTTP_TOKEN}"),
            Self::ClaudeCode => Some("${P2A_MCP_HTTP_TOKEN}"),
            Self::Codex => Some("bearer_token_env_var=P2A_MCP_HTTP_TOKEN"),
            Self::GeminiCli => Some("${P2A_MCP_HTTP_TOKEN}"),
            Self::Claude | Self::Windsurf | Self::Antigravity | Self::Cline | Self::Zed => None,
        }
    }
}

pub(super) fn build_stdio_client_payload(
    client: McpClientPreset,
    command: &str,
    mcp_args: Vec<String>,
) -> serde_json::Value {
    match client {
        McpClientPreset::Vscode => serde_json::json!({
            "servers": {
                "prompt2aws": {
                    "type": "stdio",
                    "command": command,
                    "args": mcp_args
                }
            }
        }),
        McpClientPreset::Zed => serde_json::json!({
            "context_servers": {
                "prompt2aws": {
                    "source": "custom",
                    "command": command,
                    "args": mcp_args
                }
            }
        }),
        McpClientPreset::Cline => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "command": command,
                    "args": mcp_args,
                    "disabled": false,
                    "autoApprove": []
                }
            }
        }),
        McpClientPreset::Claude
        | McpClientPreset::Cursor
        | McpClientPreset::Windsurf
        | McpClientPreset::Antigravity
        | McpClientPreset::ClaudeCode
        | McpClientPreset::Codex
        | McpClientPreset::GeminiCli => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "command": command,
                    "args": mcp_args
                }
            }
        }),
    }
}

pub(super) fn build_http_client_payload(
    client: McpClientPreset,
    endpoint_url: &str,
) -> Result<serde_json::Value, CliFailure> {
    if client.http_env_token_syntax().is_none() {
        return Err(CliFailure::runtime(format!(
            "UNSUPPORTED_CLIENT_HTTP_ENV: preset '{}' does not document safe env-var interpolation for HTTP Authorization headers; refusing to embed a raw token in config",
            client.as_str()
        ))
        .with_error_code("UNSUPPORTED_CLIENT_HTTP_ENV")
        .with_hint(format!(
            "Use `--transport stdio` for '{}', or manually configure URL '{endpoint_url}' with `Authorization: Bearer <token>` from env `P2A_MCP_HTTP_TOKEN` (`prompt2aws open --print-url`)",
            client.as_str()
        ))
        .with_next_command(format!(
            "prompt2aws mcp-config --client {} --transport stdio",
            client.as_str()
        )));
    }
    Ok(match client {
        McpClientPreset::Vscode => serde_json::json!({
            "servers": {
                "prompt2aws": {
                    "type": "http",
                    "url": endpoint_url,
                    "headers": {
                        "Authorization": "Bearer ${env:P2A_MCP_HTTP_TOKEN}"
                    }
                }
            }
        }),
        McpClientPreset::Cursor => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "url": endpoint_url,
                    "headers": {
                        "Authorization": "Bearer ${env:P2A_MCP_HTTP_TOKEN}"
                    }
                }
            }
        }),
        McpClientPreset::ClaudeCode => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "type": "http",
                    "url": endpoint_url,
                    "headers": {
                        "Authorization": "Bearer ${P2A_MCP_HTTP_TOKEN}"
                    }
                }
            }
        }),
        McpClientPreset::Codex => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "url": endpoint_url,
                    "bearer_token_env_var": "P2A_MCP_HTTP_TOKEN"
                }
            }
        }),
        McpClientPreset::GeminiCli => serde_json::json!({
            "mcpServers": {
                "prompt2aws": {
                    "httpUrl": endpoint_url,
                    "headers": {
                        "Authorization": "Bearer ${P2A_MCP_HTTP_TOKEN}"
                    }
                }
            }
        }),
        McpClientPreset::Claude
        | McpClientPreset::Windsurf
        | McpClientPreset::Antigravity
        | McpClientPreset::Cline
        | McpClientPreset::Zed => {
            return Err(CliFailure::runtime("unsupported HTTP env-ref client"));
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_http_server_launch_argv(
    workspace_dir: &Path,
    db_path: &Path,
    catalog_dir: Option<&Path>,
    profile: &str,
    effective: &EffectiveMcpPolicy,
    toolsets_flag: Option<&str>,
    enable_mcp_apps: bool,
    max_active: Option<u16>,
    deadline_secs: Option<u64>,
) -> Vec<String> {
    let mut argv = vec![
        "prompt2aws-server".to_string(),
        "--workspace".to_string(),
        workspace_dir.to_string_lossy().into_owned(),
        "--db".to_string(),
        db_path.to_string_lossy().into_owned(),
    ];
    if let Some(cat) = catalog_dir {
        argv.push("--catalog".to_string());
        argv.push(cat.to_string_lossy().into_owned());
    }
    argv.push("--enable-mcp-http".to_string());
    argv.push("--mcp-http-token-env".to_string());
    argv.push("P2A_MCP_HTTP_TOKEN".to_string());
    argv.push("--mcp-profile".to_string());
    argv.push(profile.to_string());
    if effective.read_only {
        argv.push("--mcp-read-only".to_string());
    }
    if let Some(ts) = toolsets_flag {
        argv.push("--mcp-toolsets".to_string());
        argv.push(ts.to_string());
    }
    if enable_mcp_apps {
        argv.push("--enable-mcp-apps".to_string());
    }
    if let Some(n) = max_active {
        argv.push("--mcp-max-active".to_string());
        argv.push(n.to_string());
    }
    if let Some(secs) = deadline_secs {
        argv.push("--mcp-deadline-secs".to_string());
        argv.push(secs.to_string());
    }
    argv
}

pub(super) fn parse_toolsets_request(
    spec: Option<&str>,
) -> Result<(Option<String>, BTreeSet<String>), CliFailure> {
    let all_set: BTreeSet<String> = KNOWN_MCP_TOOLSETS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let Some(raw) = spec else {
        return Ok((None, all_set));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CliFailure::validation(
            "--toolsets must not be empty; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle",
        ));
    }
    if trimmed.eq_ignore_ascii_case("all") {
        return Ok((Some("all".to_string()), all_set));
    }
    let mut tokens = Vec::new();
    let mut set = BTreeSet::new();
    for part in trimmed.split(',') {
        let tok = part.trim().to_ascii_lowercase();
        if tok.is_empty() {
            return Err(CliFailure::validation(
                "empty entry in --toolsets list; expected 'all' or comma-separated list from: core, workbench, eca, ai, lifecycle",
            ));
        }
        match tok.as_str() {
            "all" => return Ok((Some("all".to_string()), all_set)),
            "core" | "workbench" | "eca" | "ai" | "lifecycle" => {
                if set.insert(tok.clone()) {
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
    Ok((Some(tokens.join(",")), set))
}
