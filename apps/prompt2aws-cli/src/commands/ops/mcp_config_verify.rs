//! Read-only filesystem metadata, policy, and endpoint checks for `mcp-config --verify` (`C2-5`, `C-P1-1`).
//!
//! Strictly ZERO subprocess execution and ZERO network requests: always reports
//! `"verification_mode": "filesystem_check_only"`, `"subprocesses_executed": 0`, `"network_requests": 0`.

use std::fs;
use std::path::{Path, PathBuf};

use p2a_application::EffectiveMcpPolicy;

use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse};
use crate::commands::CliFailure;
use crate::composition_builders::{self, CliReadAccess as _};

const DEFAULT_LOOPBACK_PORT: u16 = 47831;

pub(crate) struct ResolvedMcpPaths {
    pub workspace_dir: PathBuf,
    pub db_path: PathBuf,
    pub catalog_dir: Option<PathBuf>,
}

pub(crate) struct HttpVerifyInfo {
    pub url: String,
    pub port: u16,
    pub port_source: &'static str,
    pub launch_argv: Vec<String>,
}

fn candidate_mcp_binary_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["prompt2aws-mcp.exe", "prompt2aws-mcp"]
    }
    #[cfg(not(windows))]
    {
        &["prompt2aws-mcp"]
    }
}

fn check_regular_non_symlink(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) {
                Err("symlink_rejected".to_string())
            } else if meta.is_file() && path.is_file() {
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(format!("unreadable: {err}")),
    }
}

/// Resolves `prompt2aws-mcp` adjacent to `current_exe()` or on `PATH` using read-only FS metadata.
pub(crate) fn auto_discover_mcp_binary() -> Option<String> {
    let names = candidate_mcp_binary_names();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        for name in names {
            let cand = exe_dir.join(name);
            if matches!(check_regular_non_symlink(&cand), Ok(true)) {
                return Some(cand.display().to_string());
            }
        }
    }
    let path_env = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in names {
            let cand = dir.join(name);
            if matches!(check_regular_non_symlink(&cand), Ok(true)) {
                return Some(cand.display().to_string());
            }
        }
    }
    None
}

fn verify_binary_command(command: &str, cwd: &Path) -> (bool, serde_json::Value) {
    let has_sep =
        command.contains('/') || command.contains('\\') || Path::new(command).is_absolute();
    if !has_sep {
        if command == "prompt2aws-mcp" {
            if let Some(found) = auto_discover_mcp_binary() {
                return (
                    true,
                    serde_json::json!({
                        "command": command,
                        "resolved_path": found,
                        "status": "found",
                        "is_regular_file": true,
                        "is_symlink_or_reparse": false,
                    }),
                );
            }
        }
        return (
            false,
            serde_json::json!({
                "command": command,
                "status": "not_found",
                "is_regular_file": false,
                "is_symlink_or_reparse": false,
            }),
        );
    }

    let path = Path::new(command);
    match resolve_and_check_no_reparse(path, cwd) {
        Err(err) => (
            false,
            serde_json::json!({
                "command": command,
                "status": "symlink_rejected",
                "is_regular_file": false,
                "is_symlink_or_reparse": true,
                "error": err.message,
            }),
        ),
        Ok(resolved) => match check_regular_non_symlink(&resolved) {
            Ok(true) => (
                true,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "found",
                    "is_regular_file": true,
                    "is_symlink_or_reparse": false,
                }),
            ),
            Ok(false) => (
                false,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "not_found",
                    "is_regular_file": false,
                    "is_symlink_or_reparse": false,
                }),
            ),
            Err(reason) => (
                false,
                serde_json::json!({
                    "command": command,
                    "resolved_path": resolved,
                    "status": "symlink_rejected",
                    "is_regular_file": false,
                    "is_symlink_or_reparse": reason == "symlink_rejected",
                    "error": reason,
                }),
            ),
        },
    }
}

fn verify_dir_safe(path: &Path, cwd: &Path, required_exist: bool) -> (bool, serde_json::Value) {
    if let Err(err) = resolve_and_check_no_reparse(path, cwd) {
        return (
            false,
            serde_json::json!({
                "path": path,
                "status": "symlink_rejected",
                "error": err.message,
            }),
        );
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if is_reparse_or_symlink(&meta) => (
            false,
            serde_json::json!({
                "path": path,
                "status": "symlink_rejected",
            }),
        ),
        Ok(meta) if !meta.is_dir() => (
            false,
            serde_json::json!({
                "path": path,
                "status": "not_a_directory",
            }),
        ),
        Ok(_) => (
            true,
            serde_json::json!({
                "path": path,
                "status": "ok",
            }),
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && !required_exist => (
            true,
            serde_json::json!({
                "path": path,
                "status": "not_initialized",
            }),
        ),
        Err(err) => (
            false,
            serde_json::json!({
                "path": path,
                "status": "not_found",
                "error": err.to_string(),
            }),
        ),
    }
}

pub(crate) struct McpLaunchOptions<'a> {
    pub paths: &'a ResolvedMcpPaths,
    pub profile: &'a str,
    pub effective: &'a EffectiveMcpPolicy,
    pub toolsets_flag: Option<&'a str>,
    pub enable_mcp_apps: bool,
    pub max_active: Option<u16>,
    pub deadline_secs: Option<u64>,
}

pub(crate) struct McpVerifyRequest<'a> {
    pub client_id: &'a str,
    pub transport: &'a str,
    pub command: &'a str,
    pub explicit_binary_path: bool,
    pub paths: &'a ResolvedMcpPaths,
    pub cwd: &'a Path,
    pub profile: &'a str,
    pub effective_policy: &'a EffectiveMcpPolicy,
    pub http_info: Option<&'a HttpVerifyInfo>,
    pub config_payload: serde_json::Value,
}

pub(crate) fn build_verify_report(
    req: McpVerifyRequest<'_>,
) -> Result<(bool, serde_json::Value), CliFailure> {
    let (bin_ok, bin_json) = if req.http_info.is_some() && !req.explicit_binary_path {
        (
            true,
            serde_json::json!({
                "command": req.command,
                "status": "http_transport_endpoint_unverified",
            }),
        )
    } else {
        verify_binary_command(req.command, req.cwd)
    };
    let (ws_ok, ws_json) = verify_dir_safe(&req.paths.workspace_dir, req.cwd, false);
    let db_symlink_ok = resolve_and_check_no_reparse(&req.paths.db_path, req.cwd).is_ok()
        && fs::symlink_metadata(&req.paths.db_path)
            .map(|m| !is_reparse_or_symlink(&m))
            .unwrap_or(true);
    let db_contained = req.paths.db_path.starts_with(&req.paths.workspace_dir);
    let (cat_ok, cat_json) = match req.paths.catalog_dir.as_deref() {
        Some(cat) => verify_dir_safe(cat, req.cwd, true),
        None => (true, serde_json::json!({ "status": "not_configured" })),
    };
    let endpoint_json = req.http_info.map(|info| {
        serde_json::json!({
            "url": info.url,
            "port": info.port,
            "port_source": info.port_source,
            "liveness_status": "liveness_unverified",
            "token_env_var": "P2A_MCP_HTTP_TOKEN",
            "server_launch_argv": info.launch_argv,
        })
    });
    let ok = bin_ok && ws_ok && db_symlink_ok && cat_ok;

    let report = serde_json::json!({
        "verification_mode": "filesystem_check_only",
        "subprocesses_executed": 0,
        "network_requests": 0,
        "ok": ok,
        "client": req.client_id,
        "transport": req.transport,
        "policy": {
            "policy_applied": req.effective_policy.policy_applied,
            "profile": req.profile,
            "read_only": req.effective_policy.read_only,
            "toolsets": req.effective_policy.allowed_toolsets,
            "effective_tools_count": req.effective_policy.effective_tools.len(),
        },
        "endpoint": endpoint_json,
        "checks": {
            "binary": bin_json,
            "workspace": ws_json,
            "db": {
                "path": req.paths.db_path,
                "symlink_safe": db_symlink_ok,
                "contained_in_workspace": db_contained,
            },
            "catalog": cat_json,
        },
        "config": req.config_payload,
    });
    Ok((ok, report))
}

pub(crate) fn resolve_http_endpoint(workspace_dir: &Path) -> (String, u16, &'static str) {
    let desc_port = composition_builders::build_workspace_inspect_runtime(workspace_dir)
        .ok()
        .and_then(|rt| {
            rt.read_services()
                .read_verified_runtime_descriptor()
                .ok()
                .flatten()
        })
        .map(|d| d.port)
        .filter(|p| *p != 0);
    match desc_port {
        Some(port) => (
            format!("http://127.0.0.1:{port}/mcp"),
            port,
            "runtime_descriptor",
        ),
        None => (
            format!("http://127.0.0.1:{DEFAULT_LOOPBACK_PORT}/mcp"),
            DEFAULT_LOOPBACK_PORT,
            "default",
        ),
    }
}

pub(crate) fn build_stdio_args(opts: &McpLaunchOptions<'_>) -> Vec<String> {
    let mut mcp_args = vec![
        "--workspace".to_string(),
        opts.paths.workspace_dir.to_string_lossy().into_owned(),
        "--db".to_string(),
        opts.paths.db_path.to_string_lossy().into_owned(),
    ];
    if let Some(cat) = &opts.paths.catalog_dir {
        mcp_args.push("--catalog".to_string());
        mcp_args.push(cat.to_string_lossy().into_owned());
    }
    if opts.effective.read_only {
        mcp_args.push("--read-only".to_string());
    }
    mcp_args.push("--profile".to_string());
    mcp_args.push(opts.profile.to_string());
    if let Some(ts) = opts.toolsets_flag {
        mcp_args.push("--toolsets".to_string());
        mcp_args.push(ts.to_string());
    }
    if opts.enable_mcp_apps {
        mcp_args.push("--enable-mcp-apps".to_string());
    }
    if let Some(n) = opts.max_active {
        mcp_args.push("--max-active".to_string());
        mcp_args.push(n.to_string());
    }
    if let Some(secs) = opts.deadline_secs {
        mcp_args.push("--deadline-secs".to_string());
        mcp_args.push(secs.to_string());
    }
    mcp_args
}
