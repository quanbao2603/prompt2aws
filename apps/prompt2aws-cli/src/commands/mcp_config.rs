//! `mcp-config` pure read-only MCP client snippet generator (`U11-1`, `C2-5`, `C-P1-1`).
//!
//! Strictly read-only: NEVER writes external client config files, NEVER creates `.prompt2aws`
//! or SQLite databases on disk, NEVER sends HTTP requests, and NEVER invokes subprocesses.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use clap::{Args, ValueEnum};
use p2a_application::{
    intersect_mcp_policy, EffectiveMcpPolicy, McpPolicyRequest, WorkspacePolicySpec,
    MAX_WORKSPACE_POLICY_BYTES, WORKSPACE_POLICY_REL_PATH,
};

use crate::commands::format_utils::shell_quote_argv;
pub use crate::commands::mcp_config_clients::McpClientPreset;
use crate::commands::mcp_config_clients::{
    build_http_client_payload, build_http_server_launch_argv, build_stdio_client_payload,
    parse_toolsets_request,
};
use crate::commands::mcp_config_verify::{
    auto_discover_mcp_binary, build_stdio_args, build_verify_report, resolve_http_endpoint,
    HttpVerifyInfo, ResolvedMcpPaths,
};
use crate::commands::{CliFailure, GlobalCliArgs};
use crate::composition_ws_fs::read_workspace_rel_bounded;

/// MCP transport mode (`stdio` child process or `http` Streamable HTTP `POST /mcp`) (`C-P1-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum McpTransportArg {
    #[default]
    Stdio,
    Http,
}

impl McpTransportArg {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Http => "http",
        }
    }
}

/// MCP visibility profile matching `prompt2aws-mcp --profile` (`C2-5`, `C-P1-1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum McpProfileArg {
    Full,
    Minimal,
    Reviewer,
    #[default]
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
    /// Target MCP host client (`claude`, `cursor`, `windsurf`, `antigravity`, `vscode`, `claude-code`, `cline`, `zed`, `codex`, `gemini-cli`).
    #[arg(long, value_enum)]
    pub client: McpClientPreset,
    /// Target MCP transport (`stdio` subprocess or `http` Streamable HTTP `/mcp`).
    #[arg(long, value_enum, default_value_t = McpTransportArg::Stdio)]
    pub transport: McpTransportArg,
    /// Include `--read-only` in generated `prompt2aws-mcp` arguments (or `--mcp-read-only` in HTTP server guidance).
    #[arg(long)]
    pub read_only: bool,
    /// Include `--toolsets <SPEC>` (`all` or comma-separated subset: core,workbench,eca,ai,lifecycle).
    #[arg(long, value_name = "SPEC")]
    pub toolsets: Option<String>,
    /// MCP tool visibility profile (`full`, `minimal`, `reviewer`, `architect`, `iac`; defaults to policy or `architect`).
    #[arg(long, value_enum)]
    pub profile: Option<McpProfileArg>,
    /// Binary path override (`auto` to probe adjacent/PATH `prompt2aws-mcp`, or explicit path).
    #[arg(long, value_name = "AUTO_OR_PATH")]
    pub binary_path: Option<String>,
    /// Advertise interactive MCP Apps UI resources (`--enable-mcp-apps`).
    #[arg(long)]
    pub enable_mcp_apps: bool,
    /// Maximum concurrent MCP workers (`1..=16`).
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=16))]
    pub max_active: Option<u16>,
    /// Per-request worker deadline in seconds (`5..=600`).
    #[arg(long, value_parser = clap::value_parser!(u64).range(5..=600))]
    pub deadline_secs: Option<u64>,
    /// Perform read-only filesystem metadata, policy, and endpoint checks (`filesystem_check_only`, zero subprocesses/network).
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

fn resolve_effective_policy(
    cwd: &Path,
    workspace_dir: &Path,
    read_only: bool,
    toolsets: Option<&str>,
    profile: Option<McpProfileArg>,
) -> Result<(String, EffectiveMcpPolicy, Option<String>), CliFailure> {
    let policy_spec = read_workspace_rel_bounded(
        cwd,
        workspace_dir,
        WORKSPACE_POLICY_REL_PATH,
        MAX_WORKSPACE_POLICY_BYTES,
        "workspace policy",
    )?
    .map(|raw| WorkspacePolicySpec::parse_yaml(&raw))
    .transpose()
    .map_err(|err| CliFailure::from_application_error(&err))?;

    let effective_profile = profile
        .map(|p| p.as_str().to_string())
        .or_else(|| {
            policy_spec
                .as_ref()
                .and_then(|p| p.cli.default_profile.clone())
        })
        .unwrap_or_else(|| "architect".to_string());

    let (normalized_req_ts, req_ts_set) = parse_toolsets_request(toolsets)?;
    let policy_req = McpPolicyRequest {
        read_only,
        profile: effective_profile.clone(),
        toolsets: req_ts_set.clone(),
        denied_tools: BTreeSet::new(),
    };
    let effective = intersect_mcp_policy(&policy_req, policy_spec.as_ref())
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let effective_toolsets_arg = match normalized_req_ts {
        Some(norm) => {
            if effective.allowed_toolsets.len() == req_ts_set.len() {
                Some(norm)
            } else {
                Some(
                    effective
                        .allowed_toolsets
                        .iter()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(","),
                )
            }
        }
        None if policy_spec
            .as_ref()
            .is_some_and(|p| p.mcp.allowed_toolsets.is_some()) =>
        {
            Some(
                effective
                    .allowed_toolsets
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(","),
            )
        }
        None => None,
    };

    Ok((effective_profile, effective, effective_toolsets_arg))
}

/// Builds the ready-to-paste client JSON payload for `prompt2aws-mcp` without writing files.
#[cfg(test)]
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
    let (eff_profile, eff_policy, eff_toolsets) =
        resolve_effective_policy(cwd, &paths.workspace_dir, read_only, toolsets, profile)?;
    let command = resolve_binary_command(binary_path, cwd)?;
    let mcp_args = build_stdio_args(
        &paths,
        &eff_profile,
        &eff_policy,
        eff_toolsets.as_deref(),
        false,
        None,
        None,
    );
    Ok(build_stdio_client_payload(client, &command, mcp_args))
}

pub fn run_mcp_config(args: McpConfigArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    let paths = resolve_mcp_paths(global, &cwd)?;
    let (eff_profile, eff_policy, eff_toolsets) = resolve_effective_policy(
        &cwd,
        &paths.workspace_dir,
        args.read_only,
        args.toolsets.as_deref(),
        args.profile,
    )?;

    let (payload, command, http_info) = match args.transport {
        McpTransportArg::Stdio => {
            let cmd = resolve_binary_command(args.binary_path.as_deref(), &cwd)?;
            let mcp_args = build_stdio_args(
                &paths,
                &eff_profile,
                &eff_policy,
                eff_toolsets.as_deref(),
                args.enable_mcp_apps,
                args.max_active,
                args.deadline_secs,
            );
            (
                build_stdio_client_payload(args.client, &cmd, mcp_args),
                cmd,
                None,
            )
        }
        McpTransportArg::Http => {
            let (url, port, port_source) = resolve_http_endpoint(&cwd, &paths.workspace_dir);
            let payload = build_http_client_payload(args.client, &url)?;
            let launch_argv = build_http_server_launch_argv(
                &paths.workspace_dir,
                &paths.db_path,
                paths.catalog_dir.as_deref(),
                &eff_profile,
                &eff_policy,
                eff_toolsets.as_deref(),
                args.enable_mcp_apps,
                args.max_active,
                args.deadline_secs,
            );
            let cmd = args
                .binary_path
                .as_deref()
                .map(|b| resolve_binary_command(Some(b), &cwd))
                .transpose()?
                .unwrap_or_else(|| "prompt2aws-server".to_string());
            (
                payload,
                cmd,
                Some(HttpVerifyInfo {
                    url,
                    port,
                    port_source,
                    launch_argv,
                }),
            )
        }
    };

    if !global.suppress_stderr_text() {
        eprintln!(
            "Target config ({}): {}",
            args.client.as_str(),
            args.client.target_config_path_hint()
        );
        if let Some(ref http) = http_info {
            eprintln!(
                "Note: HTTP transport does not alter a running endpoint; set P2A_MCP_HTTP_TOKEN from Web Canvas (Settings -> MCP HTTP Token) or start server with: {}",
                shell_quote_argv(&http.launch_argv)
            );
        }
    }

    if args.verify {
        let (ok, report) = build_verify_report(
            args.client.as_str(),
            args.transport.as_str(),
            &command,
            args.binary_path.is_some(),
            &paths.workspace_dir,
            &paths.db_path,
            paths.catalog_dir.as_ref(),
            &cwd,
            &eff_profile,
            &eff_policy,
            http_info.as_ref(),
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
