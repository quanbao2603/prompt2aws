//! Pure leaf protocol constants, era enum, log levels, and session control state (`M-P0-1`, `M-P0-5`).

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::tools::{ToolProfile, ToolToolset};

/// Legacy stateful MCP protocol revision supported for backward compatibility.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
/// Legacy stateful MCP `initialize` revision (`M-P0-1`, supports `outputSchema` / `structuredContent`).
pub const MCP_INITIALIZE_2025_06_18: &str = "2025-06-18";
/// Modern stateless MCP protocol revision (`M2-3`).
pub const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";
/// Supported modern stateless MCP protocol versions (`server/discover` and `_meta`).
pub const SUPPORTED_MODERN_PROTOCOL_VERSIONS: &[&str] = &[MCP_MODERN_PROTOCOL_VERSION];
/// Supported legacy stateful `initialize` protocol versions in descending preference order.
pub const SUPPORTED_INITIALIZE_VERSIONS: &[&str] =
    &[MCP_INITIALIZE_2025_06_18, MCP_PROTOCOL_VERSION];
/// Supported modern MCP protocol versions advertised by `server/discover`.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = SUPPORTED_MODERN_PROTOCOL_VERSIONS;
/// Per-request metadata key carrying the active protocol revision in MCP `2026-07-28`.
pub const META_PROTOCOL_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
/// Per-request metadata key carrying untrusted client identity in MCP `2026-07-28`.
pub const META_CLIENT_INFO_KEY: &str = "io.modelcontextprotocol/clientInfo";
/// Per-request metadata key carrying client capabilities in MCP `2026-07-28`.
pub const META_CLIENT_CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
/// Response metadata key carrying server identity in `server/discover` (`2026-07-28`).
pub const META_SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";
/// Correlation metadata key carrying `subscriptions/listen` request ID (`M-P0-5`).
pub const META_SUBSCRIPTION_ID_KEY: &str = "io.modelcontextprotocol/subscriptionId";

pub const MCP_RESTORE_RUN_KIND: &str = "mcp_restore_request";
pub const DEFAULT_MAX_ACTIVE: usize = 4;
pub const DEFAULT_DEADLINE_SECS: u64 = 120;
pub const MAX_TOTAL_SUBSCRIPTIONS: usize = 64;
pub const MAX_SUBSCRIPTIONS_PER_OWNER: usize = 16;

/// Explicit protocol era selected per request (never inferred lexicographically).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolEra {
    Legacy20250326,
    Initialize20250618,
    Modern20260728,
}

impl ProtocolEra {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Legacy20250326 => MCP_PROTOCOL_VERSION,
            Self::Initialize20250618 => MCP_INITIALIZE_2025_06_18,
            Self::Modern20260728 => MCP_MODERN_PROTOCOL_VERSION,
        }
    }

    pub const fn supports_output_schema(self) -> bool {
        matches!(self, Self::Modern20260728 | Self::Initialize20250618)
    }

    pub const fn is_legacy_session_era(self) -> bool {
        matches!(self, Self::Legacy20250326 | Self::Initialize20250618)
    }
}

/// RFC 5424 severity levels supported by MCP `2025-03-26` `logging/setLevel`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum McpLogLevel {
    Debug = 0,
    Info = 1,
    Notice = 2,
    Warning = 3,
    Error = 4,
    Critical = 5,
    Alert = 6,
    Emergency = 7,
}

impl McpLogLevel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
            Self::Alert => "alert",
            Self::Emergency => "emergency",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, (i32, String)> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "debug" => Ok(Self::Debug),
            "info" => Ok(Self::Info),
            "notice" => Ok(Self::Notice),
            "warning" => Ok(Self::Warning),
            "error" => Ok(Self::Error),
            "critical" => Ok(Self::Critical),
            "alert" => Ok(Self::Alert),
            "emergency" => Ok(Self::Emergency),
            other => Err((
                -32602,
                format!(
                    "invalid logging level '{other}'; expected one of debug, info, notice, warning, error, critical, alert, emergency"
                ),
            )),
        }
    }
}

/// MCP `2025-03-26` session lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionLifecycleState {
    Uninitialized,
    Initializing,
    Ready,
    Closing,
}

/// Configuration for `McpSession` execution policy, `--profile`, and `--toolsets`.
#[derive(Debug, Clone)]
pub struct McpSessionConfig {
    pub read_only: bool,
    pub enabled_toolsets: BTreeSet<ToolToolset>,
    pub tool_profile: ToolProfile,
}

impl Default for McpSessionConfig {
    fn default() -> Self {
        Self {
            read_only: false,
            enabled_toolsets: ToolToolset::all(),
            tool_profile: ToolProfile::Full,
        }
    }
}

#[derive(Debug)]
pub struct SessionControlState {
    pub(crate) lifecycle: SessionLifecycleState,
    pub(crate) negotiated_initialize_era: ProtocolEra,
    pub(crate) discovery_seen: bool,
    pub(crate) startup_read_only: bool,
    pub(crate) read_only: bool,
    pub(crate) enabled_toolsets: BTreeSet<ToolToolset>,
    pub(crate) tool_profile: ToolProfile,
    pub(crate) client_name: String,
    pub(crate) min_log_level: McpLogLevel,
    pub(crate) workspace_policy: Option<p2a_application::WorkspacePolicySpec>,
    pub(crate) effective_policy: p2a_application::EffectiveMcpPolicy,
    pub(crate) mcp_apps_enabled: bool,
    pub(crate) client_supports_mcp_apps: bool,
    pub(crate) client_supports_antigravity_ui: bool,
}

pub fn apply_logging_set_level(
    ctrl: &mut SessionControlState,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let raw = params.get("level").and_then(Value::as_str).ok_or_else(|| {
        (
            -32602,
            "missing 'level' parameter for logging/setLevel".to_string(),
        )
    })?;
    ctrl.min_log_level = McpLogLevel::parse(raw)?;
    Ok(json!({}))
}
