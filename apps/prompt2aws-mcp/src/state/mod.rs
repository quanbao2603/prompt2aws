//! Cohesive MCP policy, session control, shared runtime state, and execution context (`S4-2`).

mod exec_ctx;
mod governance_gate;
mod policy_cache;
mod policy_guard;
mod policy_loader;
mod shared_state;

pub use exec_ctx::McpExecutionContext;
pub(crate) use exec_ctx::{McpEntropyView, McpPolicyView};
pub use policy_cache::{build_web_canvas_handoff_url, format_web_canvas_handoff_url};
pub use policy_guard::McpPolicyGuard;
pub(crate) use policy_loader::evaluate_policy_guardrails;
pub use policy_loader::TrustedWaiverLoaderFn;
pub use policy_loader::{compute_effective_mcp_policy, load_workspace_policy};
pub use shared_state::{ExportWriteFn, McpSharedState};
