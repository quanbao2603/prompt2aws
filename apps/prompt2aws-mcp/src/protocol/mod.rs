//! JSON-RPC 2.0 MCP session coordinator and protocol transport/router layer (`AGENTS.md` §10 & §16.0, `S4-2`).

pub use crate::{budget, mcp_apps};

pub mod completions;
pub mod dispatch;
pub mod handshake;
pub mod http_bridge;
pub mod logging;
pub mod progress;
pub mod prompts;
pub mod resources;
pub mod session;
pub mod subscriptions_stdio;
pub mod tool_router;
pub mod transport;
pub mod worker_exec;

pub use crate::budget::{MAX_RESPONSE_BYTES, TARGET_PREVIEW_BYTES};
pub use crate::era::{
    McpLogLevel, McpSessionConfig, ProtocolEra, SessionControlState, SessionLifecycleState,
    DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE, MCP_INITIALIZE_2025_06_18,
    MCP_MODERN_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION, MCP_RESTORE_RUN_KIND,
    META_CLIENT_CAPABILITIES_KEY, META_CLIENT_INFO_KEY, META_PROTOCOL_VERSION_KEY,
    META_SERVER_INFO_KEY, META_SUBSCRIPTION_ID_KEY, SUPPORTED_INITIALIZE_VERSIONS,
    SUPPORTED_MODERN_PROTOCOL_VERSIONS, SUPPORTED_PROTOCOL_VERSIONS,
};
pub use crate::progress::{McpCancelSignal, McpProgressTracker};
pub use crate::rpc_framing::{
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ToolExecError, MAX_MCP_LINE_BYTES,
};
pub use crate::state::{
    build_web_canvas_handoff_url, compute_effective_mcp_policy, format_web_canvas_handoff_url,
    load_workspace_policy, ExportWriteFn, McpExecutionContext, McpPolicyGuard, McpSharedState,
    TrustedWaiverLoaderFn,
};
pub use crate::subscriptions::{
    McpSubscriptionHub, SubscriptionManager, MAX_SUBSCRIPTIONS_PER_OWNER, MAX_TOTAL_SUBSCRIPTIONS,
};
pub use crate::tools::{ToolProfile, ToolToolset, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION};

pub use dispatch::MAX_BATCH_ITEMS;
pub use http_bridge::{
    HttpSessionStore, McpHttpBridge, McpHttpConfig, McpHttpRejection, McpHttpRequest,
    McpHttpResponse, McpHttpSseItem, McpHttpSseRequest, MAX_MCP_HTTP_BODY_BYTES,
};
pub use session::McpSession;
pub use transport::{run_bounded_stdio_transport, run_transport_with_io, McpTransportConfig};
