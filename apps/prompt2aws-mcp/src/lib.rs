//! Model Context Protocol (MCP) `stdio` & library Streamable HTTP server for `prompt2aws` (`AGENTS.md` §10 & §16.0).
//!
//! Architectural & security invariants:
//! - `stdout` carries ONLY valid JSON-RPC 2.0 lines; all logs go strictly to `stderr`.
//! - Never opens SQLite directly or calls cloud SDKs directly; delegates all business logic
//!   strictly through injected `Arc<AppServices>` (`p2a-application`).
//! - Tags every mutation/audit with `ApprovalActor::McpAgent { client }` (`mcp-agent:<client>`).
//! - Destructive / policy-gated tools persist `pending_approval` proposals without ever returning
//!   approval tokens to the MCP agent, enforcing human approval + HMAC verification before commit.

pub mod budget;
mod budget_codec;
mod era;
pub mod handlers;
pub mod mcp_apps;
mod progress;
pub mod protocol;
mod resource_policy;
mod rpc_framing;
mod state;
mod subscriptions;
pub mod tools;

pub use protocol::mcp_apps::{
    validate_mcp_app_html_invariants, DIAGRAM_VIEWER_HTML, MAX_MCP_APP_HTML_BYTES,
    MCP_APPS_EXTENSION_ID, MCP_APP_MIME_TYPE, PROPOSAL_DIFF_HTML, UI_URI_DIAGRAM_VIEWER,
    UI_URI_PROPOSAL_DIFF,
};
pub use protocol::{
    build_web_canvas_handoff_url, compute_effective_mcp_policy, format_web_canvas_handoff_url,
    json_rpc_line_too_long_error, load_workspace_policy, read_bounded_line,
    run_bounded_stdio_transport, run_transport_with_io, BoundedLine, ExportWriteFn,
    HttpSessionStore, McpExecutionContext, McpHttpBridge, McpHttpConfig, McpHttpRejection,
    McpHttpRequest, McpHttpResponse, McpHttpSseItem, McpHttpSseRequest, McpPolicyGuard,
    McpProgressTracker, McpSession, McpSessionConfig, McpSharedState, McpSubscriptionHub,
    McpTransportConfig, ProtocolEra, SessionLifecycleState, SubscriptionManager,
    TrustedWaiverLoaderFn, DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE, MAX_BATCH_ITEMS,
    MAX_MCP_HTTP_BODY_BYTES, MAX_MCP_LINE_BYTES, MAX_RESPONSE_BYTES, MAX_SUBSCRIPTIONS_PER_OWNER,
    MAX_TOTAL_SUBSCRIPTIONS, MCP_INITIALIZE_2025_06_18, MCP_MODERN_PROTOCOL_VERSION,
    MCP_PROTOCOL_VERSION, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION, META_PROTOCOL_VERSION_KEY,
    SUPPORTED_PROTOCOL_VERSIONS, TARGET_PREVIEW_BYTES,
};
pub use tools::{
    find_effective_tool, find_policy_visible_tool, find_tool_entry, parse_tool_profile,
    parse_toolset_spec, policy_tool_catalog, profile_allows_tool, profile_tool_names,
    registered_tools, registered_tools_for, registered_tools_for_effective,
    registered_tools_for_policy, shared_policy_tool_catalog, ActionScope, McpToolAnnotations,
    McpToolAnnotationsSpec, McpToolDescriptor, McpToolEntry, ToolExecutionPolicy, ToolProfile,
    ToolToolset, KNOWN_MCP_PROFILES, KNOWN_MCP_TOOLSETS, MCP_TOOL_REGISTRY,
    P2A_TOOL_SCHEMA_VERSION_META_KEY,
};
