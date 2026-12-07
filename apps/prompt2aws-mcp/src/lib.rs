//! Model Context Protocol (MCP) `stdio` JSON-RPC 2.0 server for `prompt2aws` (`AGENTS.md` §10 & §16.0).
//!
//! Architectural & security invariants:
//! - `stdout` carries ONLY valid JSON-RPC 2.0 lines; all logs go strictly to `stderr`.
//! - Never opens SQLite directly or calls cloud SDKs directly; delegates all business logic
//!   strictly through injected `Arc<AppServices>` (`p2a-application`).
//! - Tags every mutation/audit with `ApprovalActor::McpAgent { client }` (`mcp-agent:<client>`).
//! - Destructive / policy-gated tools persist `pending_approval` proposals without ever returning
//!   approval tokens to the MCP agent, enforcing human approval + HMAC verification before commit.

pub mod handlers;
pub mod protocol;
pub mod tools;

pub use protocol::{
    json_rpc_line_too_long_error, read_bounded_line, run_bounded_stdio_transport,
    run_transport_with_io, BoundedLine, ExportWriteFn, McpExecutionContext, McpSession,
    McpSessionConfig, McpSharedState, McpTransportConfig, SessionLifecycleState,
    DEFAULT_DEADLINE_SECS, DEFAULT_MAX_ACTIVE, MAX_BATCH_ITEMS, MAX_MCP_LINE_BYTES,
    MAX_RESPONSE_BYTES, MCP_PROTOCOL_VERSION, MCP_RESULT_VERSION, MCP_TOOL_SCHEMA_VERSION,
    TARGET_PREVIEW_BYTES,
};
pub use tools::{
    parse_toolset_spec, registered_tools, registered_tools_for, McpToolAnnotations,
    McpToolDescriptor, ToolExecutionPolicy, ToolToolset,
};
