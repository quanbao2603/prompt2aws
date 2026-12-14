//! Read-only filesystem metadata, policy, and endpoint checks for `mcp-config --verify` (`C2-5`, `C-P1-1`).
//!
//! Strictly ZERO subprocess execution and ZERO network requests: always reports
//! `"verification_mode": "filesystem_check_only"`, `"subprocesses_executed": 0`, `"network_requests": 0`.

use std::fs;
use std::path::{Path, PathBuf};

use p2a_application::{
    EffectiveMcpPolicy, LoopbackRuntimeDescriptor, MAX_RUNTIME_DESCRIPTOR_BYTES,
    RUNTIME_DESCRIPTOR_REL_PATH,
};

use crate::commands::input::{is_reparse_or_symlink, resolve_and_check_no_reparse};
use crate::commands::CliFailure;
use crate::composition_ws_fs::read_workspace_rel_bounded;

const DEFAULT_LOOPBACK_PORT: u16 = 47831;

pub(super) struct ResolvedMcpPaths {
    pub workspace_dir: PathBuf,
    pub db_path: PathBuf,
    pub catalog_dir: Option<PathBuf>,
}

pub(super) struct HttpVerifyInfo {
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
pub(super) fn auto_discover_mcp_binary() -> Option<String> {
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

#[allow(clippy::too_many_arguments)]
pub(super) fn build_verify_report(
    client_id: &str,
    transport: &str,
    command: &str,
    explicit_binary_path: bool,
    workspace_dir: &Path,
    db_path: &Path,
    catalog_dir: Option<&PathBuf>,
    cwd: &Path,
    profile: &str,
    effective_policy: &EffectiveMcpPolicy,
    http_info: Option<&HttpVerifyInfo>,
    config_payload: serde_json::Value,
) -> Result<(bool, serde_json::Value), CliFailure> {
    let (bin_ok, bin_json) = if http_info.is_some() && !explicit_binary_path {
        (
            true,
            serde_json::json!({
                "command": command,
                "status": "http_transport_endpoint_unverified",
            }),
        )
    } else {
        verify_binary_command(command, cwd)
    };
    let (ws_ok, ws_json) = verify_dir_safe(workspace_dir, cwd, false);
    let db_symlink_ok = resolve_and_check_no_reparse(db_path, cwd).is_ok()
        && fs::symlink_metadata(db_path)
            .map(|m| !is_reparse_or_symlink(&m))
            .unwrap_or(true);
    let db_contained = db_path.starts_with(workspace_dir);
    let (cat_ok, cat_json) = match catalog_dir {
        Some(cat) => verify_dir_safe(cat, cwd, true),
        None => (true, serde_json::json!({ "status": "not_configured" })),
    };
    let endpoint_json = http_info.map(|info| {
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
        "client": client_id,
        "transport": transport,
        "policy": {
            "policy_applied": effective_policy.policy_applied,
            "profile": profile,
            "read_only": effective_policy.read_only,
            "toolsets": effective_policy.allowed_toolsets,
            "effective_tools_count": effective_policy.effective_tools.len(),
        },
        "endpoint": endpoint_json,
        "checks": {
            "binary": bin_json,
            "workspace": ws_json,
            "db": {
                "path": db_path,
                "symlink_safe": db_symlink_ok,
                "contained_in_workspace": db_contained,
            },
            "catalog": cat_json,
        },
        "config": config_payload,
    });
    Ok((ok, report))
}

pub(super) fn resolve_http_endpoint(
    cwd: &Path,
    workspace_dir: &Path,
) -> (String, u16, &'static str) {
    let desc_port = read_workspace_rel_bounded(
        cwd,
        workspace_dir,
        RUNTIME_DESCRIPTOR_REL_PATH,
        MAX_RUNTIME_DESCRIPTOR_BYTES,
        "runtime descriptor",
    )
    .ok()
    .flatten()
    .and_then(|raw| LoopbackRuntimeDescriptor::parse_json(&raw).ok())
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

pub(super) fn build_stdio_args(
    paths: &ResolvedMcpPaths,
    profile: &str,
    effective: &EffectiveMcpPolicy,
    toolsets_flag: Option<&str>,
    enable_mcp_apps: bool,
    max_active: Option<u16>,
    deadline_secs: Option<u64>,
) -> Vec<String> {
    let mut mcp_args = vec![
        "--workspace".to_string(),
        paths.workspace_dir.to_string_lossy().into_owned(),
        "--db".to_string(),
        paths.db_path.to_string_lossy().into_owned(),
    ];
    if let Some(cat) = &paths.catalog_dir {
        mcp_args.push("--catalog".to_string());
        mcp_args.push(cat.to_string_lossy().into_owned());
    }
    if effective.read_only {
        mcp_args.push("--read-only".to_string());
    }
    mcp_args.push("--profile".to_string());
    mcp_args.push(profile.to_string());
    if let Some(ts) = toolsets_flag {
        mcp_args.push("--toolsets".to_string());
        mcp_args.push(ts.to_string());
    }
    if enable_mcp_apps {
        mcp_args.push("--enable-mcp-apps".to_string());
    }
    if let Some(n) = max_active {
        mcp_args.push("--max-active".to_string());
        mcp_args.push(n.to_string());
    }
    if let Some(secs) = deadline_secs {
        mcp_args.push("--deadline-secs".to_string());
        mcp_args.push(secs.to_string());
    }
    mcp_args
}
