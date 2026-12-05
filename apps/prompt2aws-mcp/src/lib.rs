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
    json_rpc_line_too_long_error, read_bounded_line, BoundedLine, ExportWriteFn, McpSession,
    MAX_MCP_LINE_BYTES, MCP_PROTOCOL_VERSION, MCP_TOOL_SCHEMA_VERSION,
};
pub use tools::registered_tools;
