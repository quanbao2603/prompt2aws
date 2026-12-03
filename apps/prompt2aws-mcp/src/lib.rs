//! Model Context Protocol (MCP) `stdio` JSON-RPC 2.0 server for `prompt2aws` (`AGENTS.md` §10).
//!
//! Architectural & security invariants:
//! - `stdout` carries ONLY valid JSON-RPC 2.0 lines; all logs go strictly to `stderr`.
//! - Never opens SQLite directly or calls cloud SDKs directly; delegates all business logic
//!   to `p2a-application` through wired `RuntimeWiring`.
//! - Tags every mutation/audit with `ApprovalActor::McpAgent { client }` (`mcp-agent:<client>`).
//! - Destructive / policy-gated tools return `status: "requires_approval"` with a one-time
//!   semantically-bound `ApprovalToken` (replay rejected!).

pub mod protocol;
pub mod tools;

pub use protocol::{McpSession, MCP_PROTOCOL_VERSION, MCP_TOOL_SCHEMA_VERSION};
pub use tools::registered_tools;
