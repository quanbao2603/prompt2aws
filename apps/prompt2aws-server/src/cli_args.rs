//! CLI argument parsing, web-dir auto-detection, friendly port diagnostics, and MCP config
//! construction for `prompt2aws-server` (`W-P1-4`, `M-P1-4` #6).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Parser;

use crate::runtime_descriptor::read_runtime_descriptor_bounded;

const DEFAULT_BIND_HOST: &str = "127.0.0.1";
const DEFAULT_SERVER_PORT: u16 = 47831;

#[derive(Debug, Clone, Parser)]
#[command(
    name = "prompt2aws-server",
    version,
    about = "Local-first HTTP/SSE server for prompt2aws Web Canvas (127.0.0.1 default)"
)]
pub struct ServerArgs {
    /// Bind host (default 127.0.0.1; never exposes LAN by default).
    #[arg(long, default_value = DEFAULT_BIND_HOST)]
    pub host: String,
    /// Bind port (0 selects an ephemeral loopback port).
    #[arg(long, default_value_t = DEFAULT_SERVER_PORT)]
    pub port: u16,
    /// Fall back to an ephemeral loopback port (`:0`) if the configured port is already in use.
    #[arg(long, default_value_t = false)]
    pub auto_port: bool,
    /// Workspace directory allowlist.
    #[arg(long)]
    pub workspace: Option<PathBuf>,
    /// SQLite database path.
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Optional synced AWS icon catalog directory.
    #[arg(long)]
    pub catalog: Option<PathBuf>,
    /// Optional built frontend/web static assets directory.
    #[arg(long)]
    pub web_dir: Option<PathBuf>,
    /// Optional initial document ID for `#doc=<id>` Web Canvas deep-link URL output.
    #[arg(long)]
    pub doc: Option<String>,
    /// Print the full loopback Web Canvas URL (including `#doc=<id>` if set) to stderr after bind.
    #[arg(long, default_value_t = false)]
    pub print_url: bool,
    /// Enable optional loopback Streamable HTTP POST /mcp endpoint (requires feature `mcp-http`).
    #[arg(long, default_value_t = false)]
    pub enable_mcp_http: bool,
    /// Enable opt-in legacy 2025-06-18 / 2025-03-26 Streamable HTTP session endpoints (requires `--enable-mcp-http`).
    #[arg(long, default_value_t = false)]
    pub enable_mcp_http_legacy: bool,
    /// Enable opt-in MCP Apps UI resources (`io.modelcontextprotocol/ui`) when `--enable-mcp-http` is active.
    #[arg(long, default_value_t = false)]
    pub enable_mcp_apps: bool,
    /// Load initial 64-char lowercase hex `mcp_http_token` from the named environment variable (`--enable-mcp-http` only).
    #[arg(long)]
    pub mcp_http_token_env: Option<String>,
    /// Load initial 64-char lowercase hex `mcp_http_token` from a bounded 0600 non-symlink file (`--enable-mcp-http` only).
    #[arg(long)]
    pub mcp_http_token_file: Option<PathBuf>,
    /// Curated MCP tool profile (`full|minimal|reviewer|architect|iac`) when `--enable-mcp-http` is active.
    #[arg(long, default_value = "full")]
    pub mcp_profile: String,
    /// Comma-separated MCP toolsets (`all|core,workbench,eca,ai,lifecycle`) when `--enable-mcp-http` is active.
    #[arg(long, default_value = "all")]
    pub mcp_toolsets: String,
    /// Expose MCP HTTP tools in strictly read-only mode when `--enable-mcp-http` is active.
    #[arg(long, default_value_t = false)]
    pub mcp_read_only: bool,
    /// Bounded max concurrent active MCP HTTP requests (`1..=16`).
    #[arg(long)]
    pub mcp_max_active: Option<usize>,
    /// Bounded per-request MCP HTTP deadline in seconds (`5..=600`).
    #[arg(long)]
    pub mcp_deadline_secs: Option<u64>,
}

/// Validates CLI flags before container/listener startup (`M-P1-4` #6 + `W-P1-4`).
pub fn validate_server_args(args: &ServerArgs) -> Result<(), String> {
    if args.enable_mcp_http_legacy && !args.enable_mcp_http {
        return Err("--enable-mcp-http-legacy requires --enable-mcp-http".into());
    }
    if args.mcp_http_token_env.is_some() && args.mcp_http_token_file.is_some() {
        return Err("--mcp-http-token-env and --mcp-http-token-file are mutually exclusive".into());
    }
    if (args.mcp_http_token_env.is_some() || args.mcp_http_token_file.is_some())
        && !args.enable_mcp_http
    {
        return Err(
            "--mcp-http-token-env and --mcp-http-token-file require --enable-mcp-http".into(),
        );
    }
    if let Some(max_active) = args.mcp_max_active {
        if !(1..=16).contains(&max_active) {
            return Err(format!(
                "--mcp-max-active must be within 1..=16 (got {max_active})"
            ));
        }
    }
    if let Some(deadline) = args.mcp_deadline_secs {
        if !(5..=600).contains(&deadline) {
            return Err(format!(
                "--mcp-deadline-secs must be within 5..=600 (got {deadline})"
            ));
        }
    }
    if let Some(ref doc) = args.doc {
        let trimmed = doc.trim();
        if trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err("invalid --doc identifier".into());
        }
    }
    Ok(())
}

/// Resolves `--web-dir` or auto-detects `<base_dir>/frontend/web/dist` when `embed-web` is disabled
/// and `index.html` exists as a non-empty regular file (`W-P1-4`).
pub fn detect_default_web_dir_in(
    base_dir: &Path,
    explicit: Option<PathBuf>,
    embed_web_enabled: bool,
) -> Option<PathBuf> {
    if explicit.is_some() {
        return explicit;
    }
    if embed_web_enabled {
        return None;
    }
    let candidate = base_dir.join("frontend").join("web").join("dist");
    let index_html = candidate.join("index.html");
    let meta = std::fs::symlink_metadata(&index_html).ok()?;
    if meta.is_file() && meta.len() > 0 {
        Some(candidate)
    } else {
        None
    }
}

/// Auto-detects `./frontend/web/dist` from the current working directory when `--web-dir` is omitted.
pub fn resolve_effective_web_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    detect_default_web_dir_in(&cwd, explicit, cfg!(feature = "embed-web"))
}

/// Formats the canonical loopback URL, appending `#doc=<id>` when `--doc` is provided (`W-P1-4`).
pub fn format_web_canvas_url(bound: SocketAddr, doc_id: Option<&str>) -> String {
    let base = format!("http://{bound}/");
    match doc_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(doc) => format!("{base}#doc={}", encode_fragment_component(doc)),
        None => base,
    }
}

fn encode_fragment_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

/// Formats a friendly diagnostic when `TcpListener::bind` hits `AddrInUse` by consulting
/// `.prompt2aws/server-runtime.json` when available (`W-P1-4`).
pub fn describe_addr_in_use(workspace_root: &Path, addr: SocketAddr) -> String {
    match read_runtime_descriptor_bounded(workspace_root) {
        Ok(Some(desc)) if desc.port == addr.port() => format!(
            "port {} is already in use by running prompt2aws-server (pid={}, workspace_id={}, url=http://{}:{}/); reuse that Web Canvas URL or pass --auto-port / --port 0 for a parallel workspace",
            addr.port(),
            desc.pid,
            desc.workspace_id,
            desc.host,
            desc.port
        ),
        Ok(Some(desc)) => format!(
            "address {addr} is already in use (workspace runtime descriptor points to pid={} at http://{}:{}/); pass --auto-port or --port 0 to bind an ephemeral port",
            desc.pid, desc.host, desc.port
        ),
        _ => format!(
            "address {addr} is already in use; pass --auto-port or --port 0 to bind an ephemeral loopback port"
        ),
    }
}

#[cfg(feature = "mcp-http")]
pub fn build_mcp_http_config(
    args: &ServerArgs,
    workspace_root: &Path,
) -> Result<prompt2aws_mcp::McpHttpConfig, String> {
    let profile = prompt2aws_mcp::parse_tool_profile(&args.mcp_profile)?;
    let toolsets = prompt2aws_mcp::parse_toolset_spec(&args.mcp_toolsets)?;
    let max_active = args
        .mcp_max_active
        .unwrap_or(prompt2aws_mcp::DEFAULT_MAX_ACTIVE);
    if !(1..=16).contains(&max_active) {
        return Err(format!(
            "--mcp-max-active must be within 1..=16 (got {max_active})"
        ));
    }
    let deadline_secs = args
        .mcp_deadline_secs
        .unwrap_or(prompt2aws_mcp::DEFAULT_DEADLINE_SECS);
    if !(5..=600).contains(&deadline_secs) {
        return Err(format!(
            "--mcp-deadline-secs must be within 5..=600 (got {deadline_secs})"
        ));
    }
    let mut cfg = prompt2aws_mcp::McpHttpConfig::new(workspace_root.to_path_buf());
    cfg.enable_mcp_apps = args.enable_mcp_apps;
    cfg.enable_mcp_http_legacy = args.enable_mcp_http_legacy;
    cfg.read_only = args.mcp_read_only;
    cfg.tool_profile = profile;
    cfg.enabled_toolsets = toolsets;
    cfg.max_concurrent_requests = max_active;
    cfg.deadline_secs = deadline_secs;
    Ok(cfg)
}
